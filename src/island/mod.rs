mod runtime;
mod state;
mod window;

pub(crate) use state::{clear_transcript, publish_status, publish_transcript, read_status};
use std::sync::atomic::{AtomicBool, Ordering};
pub(crate) use window::export_frame;

static GUI_MODE: AtomicBool = AtomicBool::new(false);

/// Run the voice-enabled island without requiring a console.
pub(crate) fn run() -> anyhow::Result<()> {
    if window::show_existing() {
        return Ok(());
    }
    GUI_MODE.store(true, Ordering::Release);
    let result = runtime::run();
    GUI_MODE.store(false, Ordering::Release);
    result
}

/// GUI tasks cannot resume from a console prompt after user takeover.
pub(crate) fn ensure_console_input() -> anyhow::Result<()> {
    anyhow::ensure!(
        !GUI_MODE.load(Ordering::Acquire),
        "Task paused after user input. Start a new voice task to continue."
    );
    Ok(())
}

/// Show an explicit confirmation in GUI mode. CLI callers retain typed APPLY.
pub(crate) fn gui_confirm(title: &str, preview: &str) -> anyhow::Result<Option<bool>> {
    if !GUI_MODE.load(Ordering::Acquire) {
        return Ok(None);
    }
    anyhow::ensure!(
        preview.chars().count() <= 1_800 && preview.lines().count() <= 20,
        "Approval preview is too large for the island. Use the console command."
    );
    use windows::{
        Win32::UI::WindowsAndMessaging::{
            IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO,
            MessageBoxW,
        },
        core::PCWSTR,
    };
    fn wide(value: &str) -> Vec<u16> {
        value
            .chars()
            .flat_map(|c| {
                if c.is_control() && c != '\n' {
                    c.escape_default().collect::<Vec<_>>()
                } else {
                    vec![c]
                }
            })
            .collect::<String>()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect()
    }
    let title = wide(title);
    let message = wide(&format!("{preview}\n\nApply this action?"));
    let previous = read_status();
    publish_status("Awaiting approval");
    let choice = unsafe {
        MessageBoxW(
            None,
            PCWSTR(message.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND | MB_TOPMOST,
        )
    };
    if read_status() == "Awaiting approval" {
        publish_status(&previous);
    }
    Ok(Some(choice == IDYES))
}
/// Reset the island when a task finishes or returns early.
pub(crate) struct TaskStatus;

impl TaskStatus {
    pub(crate) fn start() -> Self {
        publish_status("Thinking");
        Self
    }
}

impl Drop for TaskStatus {
    fn drop(&mut self) {
        publish_status("Idle");
    }
}
