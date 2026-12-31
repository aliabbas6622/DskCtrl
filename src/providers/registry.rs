use std::{env, path::PathBuf};

#[derive(Debug, Clone)]
pub(crate) struct CliProviderStatus {
    pub(crate) id: &'static str,
    pub(crate) label: &'static str,
    pub(crate) executable: &'static str,
    pub(crate) protocol: &'static str,
    pub(crate) path: Option<PathBuf>,
    /// CLI is detected only; it is not safe to route task actions until DYNAMO
    /// has a guarded local tool and permission bridge for this protocol.
    pub(crate) ready_for_dynamo: bool,
}

pub(crate) fn discover_cli_providers() -> Vec<CliProviderStatus> {
    vec![
        status(
            super::codex::ID,
            super::codex::LABEL,
            super::codex::EXECUTABLE,
            super::codex::PROTOCOL,
            super::codex::resolve(),
        ),
        status(
            super::claude_code::ID,
            super::claude_code::LABEL,
            super::claude_code::EXECUTABLE,
            super::claude_code::PROTOCOL,
            super::claude_code::resolve(),
        ),
        status(
            super::antigravity::ID,
            super::antigravity::LABEL,
            super::antigravity::EXECUTABLE,
            super::antigravity::PROTOCOL,
            super::antigravity::resolve(),
        ),
        status(
            super::opencode::ID,
            super::opencode::LABEL,
            super::opencode::EXECUTABLE,
            super::opencode::PROTOCOL,
            super::opencode::resolve(),
        ),
    ]
}

fn status(
    id: &'static str,
    label: &'static str,
    executable: &'static str,
    protocol: &'static str,
    path: Option<PathBuf>,
) -> CliProviderStatus {
    CliProviderStatus {
        id,
        label,
        executable,
        protocol,
        ready_for_dynamo: id == super::codex::ID && path.is_some(),
        path,
    }
}

/// Resolve an executable using PATH and, on Windows, PATHEXT. This does not
/// launch the provider or inspect its environment/configuration.
pub(crate) fn resolve_executable(name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains(['/', '\\']) {
        return None;
    }
    let path = env::var_os("PATH")?;
    let extensions = executable_extensions(name);
    for directory in env::split_paths(&path) {
        for extension in &extensions {
            let candidate = directory.join(format!("{name}{extension}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn executable_extensions(name: &str) -> Vec<String> {
    if PathBuf::from(name).extension().is_some() {
        return vec![String::new()];
    }
    if cfg!(windows) {
        let path_ext = env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_owned());
        let extensions = path_ext
            .split(';')
            .filter(|extension| !extension.trim().is_empty())
            .map(|extension| extension.trim().to_owned())
            .collect::<Vec<_>>();
        if extensions.is_empty() {
            vec![".EXE".to_owned(), ".CMD".to_owned()]
        } else {
            extensions
        }
    } else {
        vec![String::new()]
    }
}
