#![cfg(unix)]
use std::{
    os::unix::fs::PermissionsExt,
    process::{Command, Stdio},
    time::Duration,
};

#[test]
fn parent_disconnect_stops_only_its_ssh() {
    let root = tempfile::tempdir().unwrap();
    let ssh = root.path().join("ssh");
    std::fs::write(&ssh, "#!/bin/sh\necho $$ > pid\nexec /bin/sleep 20\n").unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut guardian = Command::new(env!("CARGO_BIN_EXE_talpa"))
        .current_dir(root.path())
        .env("PATH", root.path())
        .args(["--ssh-guard", "127.0.0.1:12345", "test"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let path = root.path().join("pid");
    for _ in 0..100 {
        if path.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let pid = std::fs::read_to_string(path).unwrap();
    drop(guardian.stdin.take());
    assert!(guardian.wait().unwrap().success());
    assert!(
        !Command::new("/bin/kill")
            .args(["-0", pid.trim()])
            .output()
            .unwrap()
            .status
            .success()
    );
}
