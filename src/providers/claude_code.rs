use std::path::PathBuf;

pub(crate) const ID: &str = "claude-code";
pub(crate) const LABEL: &str = "Claude Code subscription";
pub(crate) const EXECUTABLE: &str = "claude";
pub(crate) const PROTOCOL: &str = "Claude Code headless JSON";

pub(crate) fn resolve() -> Option<PathBuf> {
    super::registry::resolve_executable(EXECUTABLE)
}
