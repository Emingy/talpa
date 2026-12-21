use super::types::Process;
use crate::platform;
use std::io::{Error, ErrorKind, Read, Result};
use tokio::process::Command;

pub(super) async fn start(addr: &str, target: &str) -> Result<Process> {
    let mut child = platform::quiet(
        Command::new(std::env::current_exe()?)
            .args(["--ssh-guard", addr, target])
            .stdin(std::process::Stdio::piped()),
    )
    .spawn()?;
    let pipe = child.stdin.take();
    Ok(Process { child, pipe })
}

pub(super) async fn stop(process: &mut Process) -> Result<()> {
    if process.pipe.take().is_none() {
        return process.child.kill().await;
    }
    process.child.wait().await?;
    Ok(())
}

pub fn run(args: Vec<String>) -> Result<()> {
    let [addr, target] = args.as_slice() else {
        return Err(ErrorKind::InvalidInput.into());
    };
    if !addr
        .parse::<std::net::SocketAddrV4>()
        .is_ok_and(|a| a.ip().is_loopback() && a.port() != 0)
        || !crate::core::routing::valid_ssh_target(target)
    {
        return Err(ErrorKind::InvalidInput.into());
    }
    let (closed, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = std::io::stdin().read(&mut [0u8]);
        let _ = closed.send(());
    });
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(guard(addr, target, rx))
}

async fn guard(addr: &str, target: &str, rx: tokio::sync::oneshot::Receiver<()>) -> Result<()> {
    let mut child = platform::quiet(
        Command::new("ssh")
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .args([
                "-D",
                addr,
                "-N",
                "-S",
                "none",
                "-o",
                "ControlMaster=no",
                "-o",
                "BatchMode=yes",
                "-o",
                "StrictHostKeyChecking=accept-new",
                "-o",
                "ExitOnForwardFailure=yes",
                "-o",
                "ServerAliveInterval=10",
                "-o",
                "ServerAliveCountMax=3",
                "-o",
                "ConnectTimeout=10",
                target,
            ]),
    )
    .spawn()?;
    tokio::select! {
        _=rx=>child.kill().await,
        status=child.wait()=>Err(Error::other(status?.to_string())),
    }
}
