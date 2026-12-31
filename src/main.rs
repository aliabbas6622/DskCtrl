#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod agent;
mod app;
mod browser;
mod budget;
mod config;
mod gemini;
mod island;
mod logging;
mod platform;
mod providers;
mod search;
mod speech;
mod tasks;

fn main() -> anyhow::Result<()> {
    let mut arguments = std::env::args_os().skip(1);
    let first = arguments.next();
    if first.is_none()
        || (first.as_deref() == Some(std::ffi::OsStr::new("island")) && arguments.next().is_none())
    {
        let result = island::run();
        #[cfg(target_os = "windows")]
        if let Err(error) = &result {
            show_gui_error(error);
        }
        return result;
    }

    attach_cli_console();
    run_cli()
}

#[cfg(target_os = "windows")]
fn attach_cli_console() {
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AllocConsole, AttachConsole};
    // CLI commands use the invoking terminal when one is available.
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS).is_err() {
            let _ = AllocConsole();
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn attach_cli_console() {}

#[tokio::main]
async fn run_cli() -> anyhow::Result<()> {
    app::run().await
}

#[cfg(target_os = "windows")]
fn show_gui_error(error: &anyhow::Error) {
    use windows::{
        Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW},
        core::{PCWSTR, w},
    };
    let message: Vec<u16> = format!("Dynamo could not start.\n\n{error:#}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(message.as_ptr()),
            w!("Dynamo"),
            MB_OK | MB_ICONERROR,
        );
    }
}
