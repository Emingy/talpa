use ipstack::{IpStack, IpStackConfig, IpStackStream};
use smoltcp::{
    iface::{Config, Interface, SocketSet},
    phy::{self, DeviceCapabilities, Medium},
    socket::tcp,
    time::Instant,
    wire::{HardwareAddress, IpAddress, IpCidr},
};
use std::{
    io::Result,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf},
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
};

struct Wire {
    rx: UnboundedReceiver<Vec<u8>>,
    tx: UnboundedSender<Vec<u8>>,
}

fn pair() -> (Wire, Wire) {
    let (a, b) = unbounded_channel();
    let (c, d) = unbounded_channel();
    (Wire { rx: b, tx: c }, Wire { rx: d, tx: a })
}

impl AsyncRead for Wire {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<Result<()>> {
        let Some(packet) = std::task::ready!(self.rx.poll_recv(cx)) else {
            return Poll::Pending;
        };
        buf.put_slice(&packet);
        Poll::Ready(Ok(()))
    }
}
impl AsyncWrite for Wire {
    fn poll_write(self: Pin<&mut Self>, _: &mut Context<'_>, data: &[u8]) -> Poll<Result<usize>> {
        let _ = self.tx.send(data.to_vec());
        Poll::Ready(Ok(data.len()))
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<()>> {
        Poll::Ready(Ok(()))
    }
}

struct Input(Vec<u8>);
struct Output<'a>(&'a UnboundedSender<Vec<u8>>);
impl phy::RxToken for Input {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}
impl phy::TxToken for Output<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut v = vec![0; len];
        let result = f(&mut v);
        let _ = self.0.send(v);
        result
    }
}
impl phy::Device for Wire {
    type RxToken<'a> = Input;
    type TxToken<'a> = Output<'a>;
    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ip;
        caps.max_transmission_unit = 1500;
        caps
    }
    fn receive(&mut self, _: Instant) -> Option<(Input, Output<'_>)> {
        Some((Input(self.rx.try_recv().ok()?), Output(&self.tx)))
    }
    fn transmit(&mut self, _: Instant) -> Option<Output<'_>> {
        Some(Output(&self.tx))
    }
}

const SIZE: usize = if cfg!(debug_assertions) {
    1024 * 1024
} else {
    16 * 1024 * 1024
};
static DATA: [u8; 32768] = [37; 32768];

async fn ipstack_server(wire: Wire, count: usize) {
    let mut cfg = IpStackConfig::default();
    cfg.packet_information(false).mtu(1500);
    let mut stack = IpStack::new(cfg, wire);
    let mut writers = tokio::task::JoinSet::new();
    for _ in 0..count {
        let IpStackStream::Tcp(mut tcp) = stack.accept().await.unwrap() else {
            panic!()
        };
        writers.spawn(async move {
            tcp.read_u8().await.unwrap();
            for _ in 0..SIZE / DATA.len() {
                tcp.write_all(&DATA).await.unwrap()
            }
            std::future::pending::<()>().await;
        });
    }
    std::future::pending::<()>().await;
}

async fn smol(mut wire: Wire, count: usize, server: bool) {
    let mut iface = Interface::new(Config::new(HardwareAddress::Ip), &mut wire, Instant::ZERO);
    let ip = IpAddress::v4(192, 0, 2, if server { 2 } else { 1 });
    iface.update_ip_addrs(|ips| ips.push(IpCidr::new(ip, 24)).unwrap());
    let mut sockets = SocketSet::new(Vec::new());
    let mut flows = Vec::new();
    for i in 0..count {
        let mut tcp = tcp::Socket::new(
            tcp::SocketBuffer::new(vec![0; 65535]),
            tcp::SocketBuffer::new(vec![0; 65535]),
        );
        tcp.set_ack_delay(None);
        let port = 2000 + i as u16;
        if server {
            tcp.listen(port).unwrap()
        } else {
            tcp.connect(
                iface.context(),
                (IpAddress::v4(192, 0, 2, 2), port),
                40000 + i as u16,
            )
            .unwrap()
        }
        flows.push((sockets.add(tcp), 0usize, false));
    }
    let started = std::time::Instant::now();
    loop {
        iface.poll(
            Instant::from_micros(started.elapsed().as_micros() as i64),
            &mut wire,
            &mut sockets,
        );
        for (handle, total, requested) in &mut flows {
            let tcp = sockets.get_mut::<tcp::Socket>(*handle);
            assert!(
                started.elapsed().as_secs() < 10,
                "server={server} {total} {requested} {:?}",
                tcp.state()
            );
            if !server && !*requested && tcp.can_send() {
                *requested = tcp.send_slice(&[1]).unwrap() == 1;
            }
            if server && tcp.can_recv() {
                tcp.recv_slice(&mut [0]).unwrap();
                *requested = true;
            }
            if server && *requested && tcp.can_send() && *total < SIZE {
                *total += tcp
                    .send_slice(&DATA[..DATA.len().min(SIZE - *total)])
                    .unwrap();
            }
            if !server && tcp.can_recv() {
                *total += tcp
                    .recv(|bytes| {
                        assert!(bytes.iter().all(|n| *n == 37));
                        (bytes.len(), bytes.len())
                    })
                    .unwrap();
            }
        }
        if !server && flows.iter().all(|(_, n, _)| *n == SIZE) {
            break;
        }
        tokio::task::yield_now().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn compare_tcp_downloads() {
    for count in [1, 4] {
        for stack in ["ipstack", "smoltcp"] {
            let (a, b) = pair();
            let server = if stack == "ipstack" {
                tokio::spawn(ipstack_server(a, count))
            } else {
                tokio::spawn(smol(a, count, true))
            };
            let start = std::time::Instant::now();
            let result = tokio::time::timeout(Duration::from_secs(15), smol(b, count, false)).await;
            server.abort();
            let _ = server.await;
            result.unwrap();
            println!(
                "{stack} ×{count}: {:.1} MiB/s",
                (count * SIZE) as f64 / 1048576.0 / start.elapsed().as_secs_f64()
            );
        }
    }
}
