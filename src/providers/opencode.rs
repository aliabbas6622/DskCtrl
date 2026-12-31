use std::path::PathBuf;

pub(crate) const ID: &str = "opencode";
pub(crate) const LABEL: &str = "OpenCode";
pub(crate) const EXECUTABLE: &str = "opencode";
pub(crate) const PROTOCOL: &str = "OpenCode run JSON events";

pub(crate) fn resolve() -> Option<PathBuf> {
    super::registry::resolve_executable(EXECUTABLE)
}
