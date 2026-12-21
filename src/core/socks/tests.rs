use super::utils;
use std::io::ErrorKind;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn rejects_occupied_port_before_launch() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let error = utils::connect(&addr, "localhost", &CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AddrInUse);
}

#[tokio::test]
async fn requires_socks5_without_authentication() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    for reply in [[5, 0], [5, 255], [4, 0]] {
        let server = async {
            let (mut client, _) = listener.accept().await.unwrap();
            let mut hello = [0; 3];
            client.read_exact(&mut hello).await.unwrap();
            assert_eq!(hello, [5, 1, 0]);
            client.write_all(&reply).await.unwrap();
        };
        let (_, result) = tokio::join!(server, utils::verify_socks(&addr));
        assert_eq!(result.is_ok(), reply == [5, 0]);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn waits_for_child_exit_on_stop() {
    let child = tokio::process::Command::new("/bin/sleep")
        .arg("30")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.id().unwrap();
    let shutdown = CancellationToken::new();
    shutdown.cancel();
    utils::supervise(
        super::types::Process { child, pipe: None },
        Default::default(),
        shutdown,
    )
    .await;
    assert!(
        !tokio::process::Command::new("/bin/kill")
            .args(["-0", &pid.to_string()])
            .output()
            .await
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn scaling_has_hysteresis_and_limits() {
    use super::types::*;
    use std::time::{Duration, Instant};
    let now = Instant::now();
    let ssh = crate::config::Ssh::default();
    let mut policy = Policy::default();
    let mut load = Load {
        count: 1,
        active: ssh.connections_per_tunnel,
        ..Default::default()
    };
    assert_eq!(utils::decision(&mut policy, &load, &ssh, now), 0);
    assert_eq!(utils::decision(&mut policy, &load, &ssh, now), 1);
    load.count = ssh.max_tunnels;
    load.arrivals = 10000;
    assert_eq!(utils::decision(&mut policy, &load, &ssh, now), 0);
    load.arrivals = 0;
    load.active = 0;
    assert_eq!(utils::decision(&mut policy, &load, &ssh, now), 0);
    assert_eq!(
        utils::decision(
            &mut policy,
            &load,
            &ssh,
            now + Duration::from_secs(ssh.idle_secs)
        ),
        -1
    );
}

#[test]
fn spike_expands_below_limit_and_obeys_cooldown() {
    use super::types::*;
    use std::time::{Duration, Instant};
    let now = Instant::now();
    let ssh = crate::config::Ssh::default();
    let load = Load {
        count: 1,
        arrivals: 2 * ssh.connections_per_tunnel,
        ..Default::default()
    };
    let mut state = Policy::default();
    assert_eq!(utils::decision(&mut state, &load, &ssh, now), 1);
    state.next = Some(now + Duration::from_secs(10));
    assert_eq!(utils::decision(&mut state, &load, &ssh, now), 0);
    state.before = Some(Load::default());
    assert_eq!(
        utils::decision(&mut state, &load, &ssh, now + Duration::from_secs(11)),
        0
    );
}

#[test]
fn balance_penalizes_errors_and_busy_lanes() {
    use std::sync::atomic::Ordering::Relaxed;
    let lane = super::types::Lane::default();
    let base = utils::score(&lane);
    lane.active.store(1, Relaxed);
    let active = utils::score(&lane);
    assert!(active > base);
    lane.errors.store(1, Relaxed);
    assert!(utils::score(&lane) > active);
}
