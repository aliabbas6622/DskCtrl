use std::path::PathBuf;

pub(crate) const ID: &str = "antigravity";
pub(crate) const LABEL: &str = "Antigravity";
pub(crate) const EXECUTABLE: &str = "agy";
pub(crate) const PROTOCOL: &str = "Antigravity print JSON";

pub(crate) fn resolve() -> Option<PathBuf> {
    super::registry::resolve_executable(EXECUTABLE)
}
