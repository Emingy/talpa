use etherparse::{IpNumber, Ipv4HeaderSlice, PacketBuilder, UdpHeaderSlice};
use std::{
    io::Result,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

pub(super) struct Device<T>(pub(super) T);

pub(super) fn reject_quic(packet: &[u8]) -> Option<Vec<u8>> {
    let header = Ipv4HeaderSlice::from_slice(packet).ok()?;
    if header.protocol() != IpNumber::UDP || header.is_fragmenting_payload() {
        return None;
    }
    let offset = header.slice().len();
    let udp = UdpHeaderSlice::from_slice(&packet[offset..]).ok()?;
    if udp.destination_port() != 443 {
        return None;
    }
    let mut reply = Vec::with_capacity(56);
    PacketBuilder::ipv4(header.destination(), header.source(), 64)
        .icmpv4_raw(3, 3, [0; 4])
        .write(&mut reply, &packet[..offset + 8])
        .ok()?;
    Some(reply)
}

impl<T: AsyncRead + AsyncWrite + Unpin> AsyncRead for Device<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<Result<()>> {
        let start = buf.filled().len();
        let poll = Pin::new(&mut self.0).poll_read(cx, buf);
        if poll.is_ready()
            && let Some(reply) = reject_quic(&buf.filled()[start..])
        {
            let _ = Pin::new(&mut self.0).poll_write(cx, &reply);
        }
        poll
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for Device<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}
