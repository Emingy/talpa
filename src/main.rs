// No console window on Windows — this is a tray app; logs go to a file instead.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod config;
mod core;
mod diagnostics;
mod error;
mod paths;
mod platform;
mod ui;
mod update;

use std::path::PathBuf;

use config::Config;

fn main() -> anyhow::Result<()> {
    #[cfg(windows)]
    if std::env::args().nth(1).as_deref() == Some("diagnose") {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn AttachConsole(pid: u32) -> i32;
        }
        unsafe {
            AttachConsole(u32::MAX);
        }
    }
    match std::env::args().nth(1).as_deref() {
        Some("--ssh-guard") => {
            return core::socks::guardian::run(std::env::args().skip(2).collect())
                .map_err(Into::into);
        }
        Some("--settings-window") => return ui::settings::run(),
        Some("diagnose") => return diagnostics::cli(std::env::args().skip(2).collect()),
        _ => {}
    }
    // On Unix, re-launch elevated via the platform's graphical auth prompt if not
    // already root (the tool needs root for TUN + routing/DNS). Windows uses the
    // embedded admin manifest (build.rs) instead.
    #[cfg(unix)]
    ensure_root();

    init_logging();

    // First CLI arg overrides the config path; otherwise use the standard
    // per-OS config location, creating a default template on first run.
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    let default_path =
        first.is_none() || first.as_deref() == Some(std::ffi::OsStr::new("--default-config"));
    let config_path = if default_path { args.next() } else { first }
        .map(PathBuf::from)
        .unwrap_or_else(paths::default_config_path);
    let legacy = default_path.then(|| paths::legacy_config_path(&config_path));
    config::migration::prepare(&config_path, legacy.as_deref()).inspect_err(|e| {
        log::error!(
            "{}",
            config::migration::FAILED.replace("{}", &e.to_string())
        )
    })?;
    Config::load(&config_path)?;

    // Hands the main thread to the status-bar/tray event loop. Start/stop and
    // config management happen from the tray menu; this never returns.
    ui::run(config_path.to_string_lossy().into_owned());
    Ok(())
}

#[cfg(unix)]
fn launch_args() -> Vec<String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.is_empty() {
        vec![
            "--default-config".into(),
            paths::default_config_path().to_string_lossy().into_owned(),
        ]
    } else {
        args
    }
}

/// On Unix, ensures the process runs as root. If it doesn't, re-launches the
/// same binary (with the same args) through the platform's graphical auth prompt
/// (macOS: `osascript`; Linux: `pkexec`). `elevate` never returns — it replaces
/// this unprivileged launcher with the elevated instance and exits.
#[cfg(unix)]
fn ensure_root() {
    // SAFETY: `geteuid` takes no arguments and is always safe to call.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }

    let Ok(exe) = std::env::current_exe() else {
        eprintln!("talpa: cannot determine own path to self-elevate; run with sudo.");
        std::process::exit(1);
    };

    elevate(&exe);
}

/// macOS: re-launch via osascript's "administrator privileges" prompt, then exit.
///
/// We **spawn osascript detached and exit immediately** rather than waiting on it.
/// `do shell script … with administrator privileges` blocks until the launched
/// command finishes, but the elevated instance is the long-running tray app — so
/// waiting here would keep this unprivileged launcher (and, when started from
/// Finder, its Dock icon) alive for the entire session. The orphaned osascript is
/// reparented to launchd and carries the elevated app. Output is discarded and the
/// path/args are shell- and AppleScript-escaped.
#[cfg(target_os = "macos")]
fn elevate(exe: &std::path::Path) -> ! {
    let mut cmd = sh_quote(&exe.to_string_lossy());
    for arg in launch_args() {
        cmd.push(' ');
        cmd.push_str(&sh_quote(&arg));
    }
    cmd.push_str(" >/dev/null 2>&1");

    let script = format!(
        "do shell script \"{}\" with administrator privileges",
        as_escape(&cmd)
    );
    match std::process::Command::new("osascript")
        .arg("-e")
        .arg(&script)
        .spawn()
    {
        Ok(_) => std::process::exit(0),
        Err(e) => {
            eprintln!("talpa: failed to launch elevation prompt: {e}");
            std::process::exit(1);
        }
    }
}

/// Linux: re-launch via `pkexec` (PolicyKit graphical prompt). pkexec scrubs the
/// environment, so the GUI/session variables the tray needs (display, D-Bus, XDG
/// runtime) are forwarded explicitly through `env`. Requires a PolicyKit agent in
/// the session; on Wayland the compositor may still refuse a root GUI client, in
/// which case `sudo` from a terminal is the fallback.
#[cfg(target_os = "linux")]
fn elevate(exe: &std::path::Path) -> ! {
    let mut cmd = std::process::Command::new("pkexec");
    cmd.arg("env");
    for var in [
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "XAUTHORITY",
        "XDG_RUNTIME_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
        "XDG_SESSION_TYPE",
    ] {
        if let Ok(val) = std::env::var(var) {
            cmd.arg(format!("{var}={val}"));
        }
    }
    cmd.arg(exe);
    cmd.args(launch_args());
    // pkexec runs the elevated process as its child; wait on it so this launcher
    // mirrors its lifetime (no Dock/taskbar entry exists for it on Linux anyway).
    match cmd.status() {
        Ok(s) if s.success() => std::process::exit(0),
        _ => {
            eprintln!(
                "talpa needs root privileges; elevation was cancelled or failed. Try running with sudo."
            );
            std::process::exit(1);
        }
    }
}

/// Wraps `s` in single quotes for the shell, escaping any embedded single quote.
#[cfg(target_os = "macos")]
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Escapes `\` and `"` so `s` can sit inside an AppleScript double-quoted string.
#[cfg(target_os = "macos")]
fn as_escape(s: &str) -> String {
    s.replace('\\', r"\\").replace('"', "\\\"")
}

/// Sets up logging to a file in the standard log directory, plus the terminal
/// where one exists (Unix). On Windows there is no console (see
/// `windows_subsystem`), so the file is the only sink. The file is truncated on
/// each startup, so every run begins with a fresh log.
fn init_logging() {
    use simplelog::{CombinedLogger, Config as LogConfig, LevelFilter, SharedLogger};

    let mut loggers: Vec<Box<dyn SharedLogger>> = Vec::new();

    if let Some(file_path) = paths::log_file() {
        if let Some(parent) = file_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if file_path
            .metadata()
            .is_ok_and(|info| info.len() > 8 * 1024 * 1024)
        {
            let _ = std::fs::rename(&file_path, file_path.with_extension("log.1"));
        }
        if let Ok(file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file_path)
        {
            loggers.push(simplelog::WriteLogger::new(
                LevelFilter::Info,
                LogConfig::default(),
                file,
            ));
        }
    }

    #[cfg(not(windows))]
    loggers.push(simplelog::TermLogger::new(
        LevelFilter::Info,
        LogConfig::default(),
        simplelog::TerminalMode::Mixed,
        simplelog::ColorChoice::Auto,
    ));

    let _ = CombinedLogger::init(loggers);
}
