mod state;
mod window;

pub(crate) use state::publish_status;
pub(crate) use window::run;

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
