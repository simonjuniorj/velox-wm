pub use velox_wm::{
    apps, config, dynamic_display, font, keyboard, mem_cache, notifications, system_ctrl, updates,
};

mod animation;
mod backend;
mod cursor;
mod grabs;
mod handlers;
mod shell_ui;
mod state;
mod wallpaper;
mod xwayland;

use std::{
    io::Write,
    os::unix::process::CommandExt,
    path::PathBuf,
};

use tracing_subscriber::EnvFilter;

fn crash_log_path() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|s| !s.is_empty())
                .map(|h| PathBuf::from(h).join(".local/state"))
        })
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("velox-wm").join("crash.log")
}

fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current()
            .name()
            .unwrap_or("unnamed")
            .to_string();
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown>".to_string());
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("<non-string panic>");
        let bt = std::backtrace::Backtrace::force_capture();
        tracing::error!(
            thread = %thread,
            location = %loc,
            payload = %msg,
            "velox-wm panic captured:\n{bt}"
        );
        let crash_path = crash_log_path();
        if let Some(parent) = crash_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&crash_path)
        {
            let _ = writeln!(
                file,
                "=== velox-wm panic ===\nthread: {thread}\nlocation: {loc}\npayload: {msg}\nbacktrace:\n{bt}\n"
            );
            let _ = file.flush();
        }
        let _ = std::io::stderr().flush();
        default_hook(info);
        let _ = std::io::stderr().flush();
    }));
}

fn install_process_hardening(protect_sigint: bool) {
    unsafe {
        libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = libc::SIG_IGN;
        libc::sigemptyset(&mut sa.sa_mask);
        sa.sa_flags = libc::SA_RESTART;
        for sig in [libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT] {
            libc::sigaction(sig, &sa, std::ptr::null_mut());
        }
        if protect_sigint {
            libc::sigaction(libc::SIGINT, &sa, std::ptr::null_mut());
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if let Ok(env_filter) = EnvFilter::try_from_default_env() {
        tracing_subscriber::fmt().with_env_filter(env_filter).init();
    } else {
        tracing_subscriber::fmt()
            .with_env_filter(EnvFilter::new("info"))
            .init();
    }
    install_panic_hook();

    let args: Vec<String> = std::env::args().collect();
    let force_nested = args.iter().any(|a| a == "--nested");
    let force_drm = args.iter().any(|a| a == "--drm");

    let has_parent_display =
        std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_some();
    let is_drm = !(force_nested || (!force_drm && has_parent_display));

    install_process_hardening(is_drm);
    tracing::info!(
        is_drm,
        "Process protection active (SIGTERM/SIGHUP/SIGQUIT ignored, PR_SET_DUMPABLE=0)"
    );

    let reload = if !is_drm {
        tracing::info!("Starting velox-wm in nested winit mode");
        backend::winit::run_winit()?
    } else {
        tracing::info!("Starting velox-wm in bare-metal DRM/udev mode");
        backend::udev::run_udev()?
    };

    if reload {
        if std::env::var("VELOX_SUPERVISED").as_deref() == Ok("1") {
            std::process::exit(updates::SEAMLESS_RELOAD_EXIT_CODE);
        }
        let target_bin = if std::path::Path::new("/usr/local/bin/velox-wm").exists() {
            std::path::PathBuf::from("/usr/local/bin/velox-wm")
        } else {
            std::env::current_exe()
                .map(|p| updates::clean_exe_path(&p))
                .unwrap_or_else(|_| std::path::PathBuf::from("velox-wm"))
        };
        tracing::info!(?target_bin, "Re-execing updated velox-wm seamlessly");
        let err = std::process::Command::new(&target_bin)
            .args(args.iter().skip(1))
            .exec();
        return Err(Box::new(err));
    }

    Ok(())
}
