use std::path::PathBuf;

pub(crate) const ID: &str = "codex";
pub(crate) const LABEL: &str = "Codex subscription";
pub(crate) const EXECUTABLE: &str = "codex";
pub(crate) const PROTOCOL: &str = "Codex exec JSON events";

pub(crate) fn resolve() -> Option<PathBuf> {
    super::registry::resolve_executable(EXECUTABLE)
}
