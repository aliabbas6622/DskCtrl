//! Structured, validated action calls returned by Gemini Interactions.

mod runner;
mod tool_calls;

pub(crate) use runner::run as run_task;
pub(crate) use tool_calls::{Action, parse_function_calls};
