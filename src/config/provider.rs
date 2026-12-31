use anyhow::{Context, Result, bail};
use std::{collections::HashMap, env, fs, path::PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProviderKind {
    Gemini,
    Codex,
    OpenAi,
    Anthropic,
}

impl ProviderKind {
    pub(crate) fn parse(value: &str) -> Result<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "gemini" | "google" => Ok(Self::Gemini),
            "codex" | "codex-cli" | "chatgpt-codex" => Ok(Self::Codex),
            "openai" | "chatgpt" => Ok(Self::OpenAi),
            "anthropic" | "claude" => Ok(Self::Anthropic),
            other => bail!(
                "unknown provider {other:?}; choose codex, gemini, openai, or anthropic"
            ),
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Gemini => "Gemini",
            Self::Codex => "Codex CLI (ChatGPT subscription)",
            Self::OpenAi => "OpenAI API",
            Self::Anthropic => "Anthropic API",
        }
    }
}

pub(crate) struct ProviderSettings {
    pub(crate) kind: ProviderKind,
    pub(crate) model: String,
    pub(crate) api_key: String,
}

pub(crate) fn load_provider_settings() -> Result<ProviderSettings> {
    let mut file_values = load_allowlisted_env_file()?;
    let provider_name = env::var("DYNAMO_PROVIDER")
        .ok()
        .or_else(|| file_values.remove("DYNAMO_PROVIDER"))
        .unwrap_or_else(|| {
            if crate::providers::codex::resolve().is_some()
                && crate::providers::codex::has_local_auth()
            {
                "codex".to_owned()
            } else {
                "gemini".to_owned()
            }
        });
    let kind = ProviderKind::parse(&provider_name)?;

    if kind == ProviderKind::Codex {
        let model = env::var("DYNAMO_MODEL")
            .ok()
            .or_else(|| env::var("CODEX_MODEL").ok())
            .or_else(|| file_values.remove("CODEX_MODEL"))
            .or_else(crate::providers::codex::configured_model)
            .unwrap_or_else(|| crate::providers::codex::DEFAULT_MODEL.to_owned());
        return Ok(ProviderSettings {
            kind,
            model,
            api_key: String::new(),
        });
    }

    let (key_name, model_name, default_model) = match kind {
        ProviderKind::Gemini => ("GEMINI_API_KEY", "GEMINI_MODEL", "gemini-helium"),
        ProviderKind::OpenAi => ("OPENAI_API_KEY", "OPENAI_MODEL", "gpt-5.4-mini"),
        ProviderKind::Anthropic => ("ANTHROPIC_API_KEY", "ANTHROPIC_MODEL", "claude-sonnet-5-6"),
        ProviderKind::Codex => unreachable!(),
    };
    let api_key = env::var(key_name)
        .ok()
        .or_else(|| file_values.remove(key_name))
        .with_context(|| {
            format!("{key_name} is missing from the process environment and configured .env file")
        })?;
    let model = env::var("DYNAMO_MODEL")
        .ok()
        .or_else(|| env::var(model_name).ok())
        .or_else(|| file_values.remove(model_name))
        .unwrap_or_else(|| default_model.to_owned());
    Ok(ProviderSettings {
        kind,
        model,
        api_key,
    })
}

fn load_allowlisted_env_file() -> Result<HashMap<String, String>> {
    let mut values = HashMap::new();
    let env_path = env::var_os("DYNAMO_ENV_FILE")
        .map(PathBuf::from)
        .or_else(find_neighbor_env_file);
    if let Some(env_path) = env_path.filter(|path| path.exists()) {
        let content = fs::read_to_string(&env_path)
            .with_context(|| format!("read provider settings from {}", env_path.display()))?;
        for line in content.lines() {
            let Some((name, raw_value)) = line.trim().split_once('=') else {
                continue;
            };
            let name = name.trim();
            if !matches!(
                name,
                "DYNAMO_PROVIDER"
                    | "CODEX_MODEL"
                    | "GEMINI_API_KEY"
                    | "GEMINI_MODEL"
                    | "OPENAI_API_KEY"
                    | "OPENAI_MODEL"
                    | "ANTHROPIC_API_KEY"
                    | "ANTHROPIC_MODEL"
            ) {
                continue;
            }
            let mut value = raw_value.trim();
            if value.len() >= 2
                && ((value.starts_with('"') && value.ends_with('"'))
                    || (value.starts_with('\'') && value.ends_with('\'')))
            {
                value = &value[1..value.len() - 1];
            }
            values.insert(name.to_owned(), value.to_owned());
        }
    }
    Ok(values)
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
