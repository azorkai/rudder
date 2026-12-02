// No console window for the release GUI on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::process::ExitCode;

const USAGE: &str = "rudder - a fast, lightweight native Kubernetes desktop GUI

USAGE:
    rudder [OPTIONS]

OPTIONS:
        --demo       Run against a built-in fake cluster (no kubeconfig needed)
    -V, --version    Print the version
    -h, --help       Print this help

ENVIRONMENT:
    KUBECONFIG       Colon/semicolon separated kubeconfig files (default: ~/.kube/config)
    RUST_LOG         Log filter, e.g. rudder=debug
";

/// Print to the console that started us, even for a GUI-subsystem Windows build.
fn say(text: &str, err: bool) {
    #[cfg(all(windows, not(debug_assertions)))]
    {
        use std::io::Write;
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        // SAFETY: plain Win32 call; failure (no parent console) is handled by the fallback.
        let attached = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } != 0;
        if attached && let Ok(mut f) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
            let _ = f.write_all(text.as_bytes());
            return;
        }
    }
    if err {
        eprint!("{text}");
    } else {
        print!("{text}");
    }
}

fn main() -> ExitCode {
    let mut demo = false;
    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--demo" => demo = true,
            "-V" | "--version" => {
                say(&format!("rudder {}\n", env!("CARGO_PKG_VERSION")), false);
                return ExitCode::SUCCESS;
            }
            "-h" | "--help" => {
                say(USAGE, false);
                return ExitCode::SUCCESS;
            }
            other => {
                say(
                    &format!("rudder: unknown option `{other}`\n\n{USAGE}"),
                    true,
                );
                return ExitCode::from(2);
            }
        }
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    match rudder::app::run(demo) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            say(&format!("rudder: {e}\n"), true);
            ExitCode::FAILURE
        }
    }
}
