use anyhow::{Context, Result};
use std::{collections::HashMap, env, fs, path::PathBuf};

pub(crate) struct GeminiSettings {
    pub(crate) api_key: String,
    pub(crate) model: String,
}

pub(crate) fn load_gemini_settings() -> Result<GeminiSettings> {
    let mut file_values = HashMap::new();
    let env_path = env::var_os("DYNAMO_ENV_FILE")
        .map(PathBuf::from)
        .or_else(find_neighbor_env_file);
    if let Some(env_path) = env_path.filter(|path| path.exists()) {
        let content = fs::read_to_string(&env_path)
            .with_context(|| format!("read Gemini settings from {}", env_path.display()))?;
        for line in content.lines() {
            let Some((name, raw_value)) = line.trim().split_once('=') else {
                continue;
            };
            let name = name.trim();
            if !matches!(name, "GEMINI_API_KEY" | "GEMINI_MODEL") {
                continue;
            }
            let mut value = raw_value.trim();
            if value.len() >= 2
                && ((value.starts_with('"') && value.ends_with('"'))
                    || (value.starts_with('\'') && value.ends_with('\'')))
            {
                value = &value[1..value.len() - 1];
            }
            file_values.insert(name.to_string(), value.to_string());
        }
    }
    let api_key = env::var("GEMINI_API_KEY")
        .ok()
        .or_else(|| file_values.remove("GEMINI_API_KEY"))
        .context(
            "GEMINI_API_KEY is missing from the process environment and configured .env file",
        )?;
    let model = env::var("DYNAMO_MODEL")
        .ok()
        .or_else(|| env::var("GEMINI_MODEL").ok())
        .or_else(|| file_values.remove("GEMINI_MODEL"))
        .unwrap_or_else(|| "gemini-helium".into());
    Ok(GeminiSettings { api_key, model })
}

fn find_neighbor_env_file() -> Option<PathBuf> {
    let mut starting_points = Vec::new();
    if let Ok(current_dir) = env::current_dir() {
        starting_points.push(current_dir);
    }
    if let Ok(executable) = env::current_exe() {
        if let Some(parent) = executable.parent() {
            starting_points.push(parent.to_path_buf());
        }
    }
    for starting_point in starting_points {
        for ancestor in starting_point.ancestors() {
            let candidate = ancestor.join("whiteboard-teacher").join(".env");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}
