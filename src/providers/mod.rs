//! Provider-specific request/response adapters for DYNAMO's canonical tools.
//!
//! API adapters may ask a model to select only the declared local functions.
//! The runner remains responsible for validating scope, approvals, and every
//! local action.

mod anthropic;
mod antigravity;
mod claude_code;
mod cli_reply;
pub(crate) mod codex;
mod openai;
mod opencode;
mod registry;

pub(crate) use cli_reply::ask as ask_cli_provider;
pub(crate) use registry::discover_cli_providers;

use crate::config::{ProviderKind, ProviderSettings};
use anyhow::Result;
use serde_json::Value;

pub(crate) async fn request_actions(
    settings: &ProviderSettings,
    task: &str,
    ui_state: &str,
) -> Result<(String, String, Value)> {
    let tools = crate::gemini::action_tools_for_task(task);
    match settings.kind {
        ProviderKind::Gemini => crate::gemini::request_actions(task, ui_state).await,
        ProviderKind::Codex => {
            codex::request_actions(&settings.model, task, ui_state, &tools).await
        }
        ProviderKind::OpenAi => {
            openai::request_actions(&settings.api_key, &settings.model, task, ui_state, &tools)
                .await
        }
        ProviderKind::Anthropic => {
            anthropic::request_actions(&settings.api_key, &settings.model, task, ui_state, &tools)
                .await
        }
    }
}

pub(crate) async fn continue_actions(
    settings: &ProviderSettings,
    model: &str,
    task: &str,
    history: &Value,
) -> Result<Value> {
    anyhow::ensure!(
        model == settings.model,
        "DYNAMO provider model changed during the task"
    );
    let tools = crate::gemini::action_tools_for_task(task);
    match settings.kind {
        ProviderKind::Gemini => crate::gemini::continue_actions(model, task, history).await,
        ProviderKind::Codex => codex::continue_actions(model, history, &tools).await,
        ProviderKind::OpenAi => {
            openai::continue_actions(&settings.api_key, model, history, &tools).await
        }
        ProviderKind::Anthropic => {
            anthropic::continue_actions(&settings.api_key, model, history, &tools).await
        }
    }
}
