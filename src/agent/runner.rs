use super::{Action, parse_function_calls};
use crate::{
    browser,
    budget::{MAX_TASK_COST_USD, MAX_TASK_STEPS, TaskBudget},
    config::load_provider_settings,
    logging, platform, providers,
    tasks::{self, FileTask, PowerShellTask},
};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{self, Write},
};
use std::{
    future::Future,
    time::{Duration, Instant},
};

const OUTPUT_TOKEN_CAP: u64 = 1_024;
const TOOL_SCHEMA_ESTIMATE: usize = 5_000;

pub(crate) async fn run(task: &str, ui_state: &str) -> Result<()> {
    let _island_status = crate::island::TaskStatus::start();
    let started = Instant::now();
    let control = platform::TakeoverGuard::start()?;
    checkpoint(&control)?;
    let mut effective_task = task.to_owned();
    let mut effective_ui_state = ui_state.to_owned();
    if platform::open_youtube_search(task)? {
        checkpoint(&control)?;
        return logging::record("youtube-search", started, "ok", "local browser launch");
    }
    if let Some(continuation) = platform::open_from_task(task)? {
        checkpoint(&control)?;
        effective_task = continuation;
        if effective_task.is_empty() {
            println!("Opening the app was handled locally; no Gemini request was needed.");
            return logging::record("open-app", started, "ok", "local launch or focus");
        }
        effective_ui_state = platform::capture_foreground(3).unwrap_or_default();
    } else if effective_ui_state.is_empty() {
        effective_ui_state = platform::capture_foreground(3).unwrap_or_default();
    }
    checkpoint(&control)?;
    let settings = load_provider_settings()?;
    let mut budget = TaskBudget::new_for_provider(settings.kind, &settings.model)?;
    println!("Provider: {} ({})", settings.kind.label(), settings.model);
    let input_estimate =
        estimate_tokens(effective_task.len() + effective_ui_state.len() + TOOL_SCHEMA_ESTIMATE);
    let reservation = budget.try_reserve(input_estimate, OUTPUT_TOKEN_CAP)?;
    checkpoint(&control)?;
    let request = await_with_control(
        &control,
        providers::request_actions(&settings, &effective_task, &effective_ui_state),
    )
    .await;
    let (model, initial_input, mut interaction) = match request {
        Ok(result) => result,
        Err(error) => {
            let _ = logging::record(
                "agent-task",
                started,
                "error",
                "initial model request failed",
            );
            return Err(error);
        }
    };
    commit_usage(
        &mut budget,
        reservation,
        &interaction,
        input_estimate,
        &model,
    )?;
    let mut history = vec![json!({"type": "user_input", "content": initial_input})];
    let mut action_count = 0u32;
    let mut action_fingerprints = HashMap::<String, u8>::new();
    let mut ui_snapshot: Option<platform::ControlSnapshot> = None;

    loop {
        let steps = interaction
            .get("steps")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let actions = parse_function_calls(&Value::Array(steps.clone()))
            .map_err(|error| anyhow::anyhow!("model action validation failed: {error}"))?;
        let response_status = interaction
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        if actions.is_empty() {
            anyhow::ensure!(
                response_status == "completed",
                "Gemini task interaction ended with status {response_status}; no completion assumed"
            );
        } else {
            anyhow::ensure!(
                matches!(
                    response_status,
                    "requires_action" | "in_progress" | "completed"
                ),
                "Gemini task interaction ended with status {response_status}; returned actions were not run"
            );
        }
        history.extend(steps.iter().cloned());
        if actions.is_empty() {
            print_final_text(&interaction);
            println!(
                "Task completed after {} action(s); estimated model cost ${:.4} (limit ${:.2}).",
                action_count,
                budget.cost_usd(),
                MAX_TASK_COST_USD
            );
            return logging::record(
                "agent-task",
                started,
                "ok",
                &format!(
                    "actions={action_count};estimated_cost_usd={:.6}",
                    budget.cost_usd()
                ),
            );
        }

        let call_steps = steps
            .iter()
            .filter(|step| step.get("type").and_then(Value::as_str) == Some("function_call"))
            .collect::<Vec<_>>();
        anyhow::ensure!(
            call_steps.len() == actions.len(),
            "validated action count does not match model calls"
        );
        let mut results = Vec::with_capacity(actions.len());
        for (call, action) in call_steps.into_iter().zip(actions) {
            checkpoint(&control)?;
            let call_id = call
                .get("id")
                .and_then(Value::as_str)
                .context("model function call has no id")?;
            let name = call
                .get("name")
                .and_then(Value::as_str)
                .context("model function call has no name")?;
            action_count += 1;
            if action_count > MAX_TASK_STEPS {
                anyhow::bail!("task reached the {MAX_TASK_STEPS}-action limit");
            }
            let fingerprint = format!("{action:?}");
            let repeats = action_fingerprints.entry(fingerprint).or_default();
            *repeats = repeats.saturating_add(1);
            if *repeats > 2 {
                let message = format!(
                    "stopped repeated tool loop after the same action was requested {repeats} times: {}",
                    action.summary()
                );
                let _ = logging::record("agent-task", started, "error", &clean(&message));
                anyhow::bail!("{message}");
            }
            // Count a local tool execution as a step too, independently of its model call.
            let action_reservation = budget.try_reserve(0, 0)?;
            budget.commit(action_reservation, 0, 0)?;

            if !path_scope_allowed(&action, &effective_task) {
                let message = format!(
                    "refused tool action because its scope was not explicit in the user's task: {}",
                    action.summary()
                );
                if is_soft_refusal_readonly(&action) {
                    let _ = logging::record("agent-task", started, "refused", &clean(&message));
                    results.push(json!({
                        "type": "function_result",
                        "name": name,
                        "call_id": call_id,
                        "result": [{"type": "text", "text": format!("Tool unavailable for this request: {message}. Answer the user directly or choose a tool that directly matches their request.")}]
                    }));
                    continue;
                }
                let _ = logging::record("agent-task", started, "error", &clean(&message));
                anyhow::bail!("{message}");
            }
            let result_text = {
                crate::island::publish_status("Working");
                println!(
                    "\n{}{}",
                    if action.requires_approval() {
                        "APPROVAL PATH: "
                    } else {
                        "Running read-only: "
                    },
                    action.summary()
                );
                let _console_input = action
                    .requires_approval()
                    .then(|| control.allow_console_input());
                let result =
                    execute_action(action, &effective_task, &mut ui_snapshot, &control).await;
                drop(_console_input);
                checkpoint(&control)?;
                match result {
                    Ok(result) if !result.trim().is_empty() => clean(&result),
                    Ok(_) => {
                        let message = "local action returned an empty result".to_owned();
                        let _ = logging::record("agent-task", started, "error", &message);
                        anyhow::bail!("{message}");
                    }
                    Err(error) => {
                        let message =
                            format!("local action failed: {}", clean(&format!("{error:#}")));
                        let _ = logging::record("agent-task", started, "error", &message);
                        anyhow::bail!("{message}");
                    }
                }
            };
            results.push(json!({
                "type": "function_result",
                "name": name,
                "call_id": call_id,
                "result": [{"type": "text", "text": result_text}]
            }));
        }
        history.extend(results);
        let history_size = serde_json::to_vec(&history)?.len();
        anyhow::ensure!(
            history_size <= 48_000,
            "task context exceeded the 48 KB continuation limit"
        );
        let input_estimate = estimate_tokens(history_size + TOOL_SCHEMA_ESTIMATE);
        let reservation = budget.try_reserve(input_estimate, OUTPUT_TOKEN_CAP)?;
        checkpoint(&control)?;
        crate::island::publish_status("Thinking");
        let continuation = Value::Array(history.clone());
        interaction = match await_with_control(
            &control,
            providers::continue_actions(&settings, &model, &effective_task, &continuation),
        )
        .await
        {
            Ok(interaction) => interaction,
            Err(error) => {
                let message = format!("Gemini continuation failed: {error:#}");
                let _ = logging::record("agent-task", started, "error", &clean(&message));
                anyhow::bail!("{message}");
            }
        };
        commit_usage(
            &mut budget,
            reservation,
            &interaction,
            input_estimate,
            &model,
        )?;
    }
}

async fn await_with_control<T, F>(control: &platform::TakeoverGuard, future: F) -> Result<T>
where
    F: Future<Output = Result<T>>,
{
    tokio::pin!(future);
    loop {
        tokio::select! {
            result = &mut future => {
                checkpoint(control)?;
                return result;
            }
            () = tokio::time::sleep(Duration::from_millis(100)) => checkpoint(control)?,
        }
    }
}

fn checkpoint(control: &platform::TakeoverGuard) -> Result<()> {
    anyhow::ensure!(
        !control.stop_requested(),
        "task stopped by user (Escape pressed twice)"
    );
    if control.takeover_requested() {
        crate::island::ensure_console_input()?;
        crate::island::publish_status("Paused");
        println!(
            "\nTask paused because you used the keyboard or moved the mouse. Type RESUME to continue; to stop, press Escape twice, then press Enter."
        );
        let _console_input = control.allow_console_input();
        let mut answer = String::new();
        loop {
            if control.stop_requested() {
                anyhow::bail!("task stopped by user (Escape pressed twice)");
            }
            answer.clear();
            io::stdin().read_line(&mut answer)?;
            if answer.trim().eq_ignore_ascii_case("RESUME") {
                control.resume()?;
                crate::island::publish_status("Working");
                break;
            }
            println!("Type RESUME to continue, or press Escape twice, then press Enter to stop.");
        }
    }
    anyhow::ensure!(
        !control.stop_requested(),
        "task stopped by user (Escape pressed twice)"
    );
    Ok(())
}

fn path_scope_allowed(action: &Action, task: &str) -> bool {
    let task = normalize(task);
    let required_paths = match action {
        Action::FilesLargest { path, .. }
        | Action::FilesFindText { path, .. }
        | Action::FilesRenamePrefix { path, .. }
        | Action::FilesSortByType { path } => vec![path.as_path()],
        Action::FilesZip {
            source,
            destination,
        } => vec![source.as_path(), destination.as_path()],
        Action::OfficeTotals {
            source,
            destination,
        }
        | Action::OfficeCopyTable {
            source,
            destination,
        }
        | Action::OfficeExportPdf {
            source,
            destination,
        } => {
            vec![source.as_path(), destination.as_path()]
        }
        Action::OfficeEditHeading {
            source,
            destination,
            replacement,
        } => {
            let paths_explicit = [source.as_path(), destination.as_path()]
                .into_iter()
                .all(|path| path_is_explicit(&task, &normalize(&path.to_string_lossy())));
            return paths_explicit && task.contains(&normalize(replacement.trim()));
        }
        Action::WebCatalogSearch { fixture, query } => {
            return task_mentions_mock_web(&task)
                && path_is_explicit(&task, &normalize(&fixture.to_string_lossy()))
                && phrase_is_explicit(&task, query);
        }
        Action::WebPrepareForm { fixture, values } => {
            let Some(values) = values.as_object() else {
                return false;
            };
            return task_mentions_mock_web(&task)
                && path_is_explicit(&task, &normalize(&fixture.to_string_lossy()))
                && values.iter().all(|(name, value)| {
                    task.contains(&name.to_lowercase())
                        && value.as_str().is_some_and(|text| {
                            !text.is_empty() && task.contains(&text.to_lowercase())
                        })
                });
        }
        Action::WebInspectDownload {
            fixture,
            expected_name,
        } => {
            return task_mentions_mock_web(&task)
                && path_is_explicit(&task, &normalize(&fixture.to_string_lossy()))
                && task.contains(&expected_name.to_lowercase());
        }
        Action::WebExportPrices {
            source,
            destination,
        } => {
            return task_mentions_mock_web(&task)
                && [source.as_path(), destination.as_path()]
                    .into_iter()
                    .all(|path| path_is_explicit(&task, &normalize(&path.to_string_lossy())));
        }
        Action::FindxSearch { query } => {
            return findx_scope_allowed(&task, query);
        }
        Action::ProcessNames { .. } => {
            return task_requests_running_processes(&task);
        }
        Action::UiaSnapshot => {
            return task_mentions_ui(&task);
        }
        Action::UiaInvoke { .. } => {
            return task_mentions_ui(&task)
                && ["click", "press", "open", "choose", "select", "submit"]
                    .iter()
                    .any(|verb| task.contains(verb));
        }
        Action::UiaSetValue { value, .. } => {
            let value = value.trim().to_lowercase();
            return task_mentions_ui(&task)
                && ["type", "enter", "fill", "write", "set"]
                    .iter()
                    .any(|verb| task.contains(verb))
                && !value.is_empty()
                && task.contains(&value);
        }
        Action::BrowserTabs | Action::BrowserSnapshot { .. } => {
            return task_mentions_browser(&task);
        }
        Action::OpenApp { name } => {
            let target = name.trim().to_lowercase();
            return !target.is_empty() && task.contains(&target);
        }
        Action::WindowRect => return true,
        Action::PointerClick { .. }
        | Action::PointerDrag { .. }
        | Action::DrawStrokes { .. } => {
            return task_allows_pointer(&task);
        }
        Action::KeyboardType { text } => {
            let t = text.trim().to_lowercase();
            return task_allows_keyboard(&task) && !t.is_empty() && task.contains(&t);
        }
        Action::KeyboardKey { .. } => {
            return task_allows_keyboard(&task) || task_allows_pointer(&task);
        }
    };
    required_paths.into_iter().all(|path| {
        let candidate = normalize(&path.to_string_lossy());
        path_is_explicit(&task, &candidate)
    })
}

fn is_soft_refusal_readonly(action: &Action) -> bool {
    matches!(
        action,
        Action::ProcessNames { .. }
            | Action::BrowserTabs
            | Action::BrowserSnapshot { .. }
            | Action::UiaSnapshot
    )
}

fn task_requests_running_processes(task: &str) -> bool {
    let words = task
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>();
    let asks_to_list = words.iter().any(|word| {
        [
            "list", "show", "see", "display", "tell", "which", "what", "whats", "check", "find",
            "get", "are", "any",
        ]
        .iter()
        .any(|verb| word.eq_ignore_ascii_case(verb))
    });
    let names_processes = words.iter().any(|word| {
        [
            "process",
            "processes",
            "app",
            "apps",
            "application",
            "applications",
            "program",
            "programs",
            "task",
            "tasks",
            "window",
            "windows",
        ]
        .iter()
        .any(|term| word.eq_ignore_ascii_case(term))
    });
    let indicates_running = words.iter().any(|word| {
        ["running", "open", "opened", "currently", "active", "background"]
            .iter()
            .any(|term| word.eq_ignore_ascii_case(term))
    });
    let mentions_running_direct = words.iter().any(|word| {
        ["running", "process", "processes"]
            .iter()
            .any(|term| word.eq_ignore_ascii_case(term))
    });
    (asks_to_list && names_processes && indicates_running)
        || (asks_to_list && mentions_running_direct)
}

fn task_mentions_browser(task: &str) -> bool {
    [
        "browser", "tab", "tabs", "page", "pages", "chrome", "edge", "firefox", "brave", "opera",
        "vivaldi", "arc", "website", "site", "url", "youtube",
    ]
    .iter()
    .any(|term| {
        task.split(|ch: char| !ch.is_alphanumeric())
            .any(|word| word.eq_ignore_ascii_case(term))
    })
}

fn task_allows_pointer(task: &str) -> bool {
    [
        "draw", "sketch", "paint", "canvas", "house", "shape", "circle", "square", "triangle",
        "line", "click", "drag", "mouse", "pointer", "move", "select", "make", "create",
    ]
    .iter()
    .any(|term| task.contains(term))
}

fn task_allows_keyboard(task: &str) -> bool {
    ["type", "write", "enter", "press", "hotkey", "shortcut", "key", "save"]
        .iter()
        .any(|term| task.contains(term))
}

fn task_mentions_ui(task: &str) -> bool {
    [
        "ui", "window", "screen", "app", "button", "form", "field", "click", "type", "enter",
        "select", "press", "interact",
    ]
    .iter()
    .any(|term| task.contains(term))
}

fn task_mentions_mock_web(task: &str) -> bool {
    [
        "mock",
        "fixture",
        "local catalog",
        "local prices",
        "local form",
    ]
    .iter()
    .any(|term| task.contains(term))
}

fn phrase_is_explicit(task: &str, phrase: &str) -> bool {
    let phrase = phrase.trim().to_lowercase();
    !phrase.is_empty() && task.contains(&phrase)
}

fn findx_scope_allowed(task: &str, query: &str) -> bool {
    let task = task.to_lowercase();
    let query_terms = query
        .split_whitespace()
        .map(|term| {
            term.trim_matches(|ch: char| !ch.is_alphanumeric())
                .to_lowercase()
        })
        .filter(|term| !term.is_empty())
        .collect::<Vec<_>>();
    if query_terms.is_empty()
        || query.chars().count() > 2_000
        || query_terms.iter().any(|term| term.len() > 128)
    {
        return false;
    }
    let user_asked_to_search = ["find", "search", "locate", "look for"]
        .iter()
        .any(|verb| task.contains(verb));
    let user_scoped_to_pc = ["pc", "computer", "drive", "files", "file"]
        .iter()
        .any(|scope| task.contains(scope));
    let task_terms = task
        .split_whitespace()
        .map(|term| {
            term.trim_matches(|ch: char| !ch.is_alphanumeric())
                .to_lowercase()
        })
        .filter(|term| !term.is_empty())
        .collect::<Vec<_>>();
    let query_is_verbatim_phrase = task_terms
        .windows(query_terms.len())
        .any(|window| window == query_terms.as_slice());
    user_asked_to_search && user_scoped_to_pc && query_is_verbatim_phrase
}

fn path_is_explicit(task: &str, candidate: &str) -> bool {
    if candidate.is_empty() {
        return false;
    }
    task.match_indices(candidate).any(|(start, _)| {
        let end = start + candidate.len();
        let before_ok = task[..start]
            .chars()
            .next_back()
            .is_none_or(|ch| !is_path_char(ch));
        let after_ok = task[end..]
            .chars()
            .next()
            .is_none_or(|ch| !is_path_char(ch));
        before_ok && after_ok
    })
}

fn is_path_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '\\' | '/')
}

fn normalize(value: &str) -> String {
    value
        .trim_matches(['"', '\''])
        .replace("\\\\?\\", "")
        .replace('/', "\\")
        .to_lowercase()
}

fn estimate_tokens(bytes: usize) -> u64 {
    // Conservative character-based bound including a fixed tool-schema margin.
    u64::try_from(bytes.saturating_add(2) / 3 + 256).unwrap_or(u64::MAX)
}

fn commit_usage(
    budget: &mut TaskBudget,
    reservation: crate::budget::Reservation,
    interaction: &Value,
    fallback_input: u64,
    model: &str,
) -> Result<()> {
    let usage = interaction.get("usage");
    let input = usage
        .and_then(|value| value.get("total_input_tokens").and_then(Value::as_u64))
        .zip(usage.and_then(|value| value.get("total_tool_use_tokens").and_then(Value::as_u64)))
        .map(|(input, tool)| input.saturating_add(tool))
        .or_else(|| usage.and_then(|value| value.get("total_input_tokens").and_then(Value::as_u64)))
        .unwrap_or(fallback_input);
    let output = usage
        .and_then(|value| value.get("total_output_tokens").and_then(Value::as_u64))
        .unwrap_or(OUTPUT_TOKEN_CAP);
    let thoughts = usage
        .and_then(|value| value.get("total_thought_tokens").and_then(Value::as_u64))
        .unwrap_or(0);
    budget.commit(reservation, input, output.saturating_add(thoughts))?;
    let _ = logging::record_model_usage(
        "agent-task",
        model,
        Some(input),
        Some(output.saturating_add(thoughts)),
    );
    Ok(())
}

async fn execute_action(
    action: Action,
    task: &str,
    ui_snapshot: &mut Option<platform::ControlSnapshot>,
    control: &platform::TakeoverGuard,
) -> Result<String> {
    match action {
        Action::FilesLargest { path, count } => {
            tasks::run_file_task(FileTask::Largest { path, count })?;
            Ok("Largest-file listing completed; results were shown locally.".into())
        }
        Action::FilesFindText { path, query } => {
            tasks::run_file_task(FileTask::FindText { path, query })?;
            Ok("Text search completed; matches were shown locally.".into())
        }
        Action::FindxSearch { query } => {
            let results = crate::search::search_findx(&query)?;
            let bounded = results.chars().take(12_000).collect::<String>();
            println!("FindX results:\n{bounded}");
            Ok(bounded)
        }
        Action::ProcessNames { limit } => {
            let result = tasks::run_powershell_task(PowerShellTask::ProcessNames { limit })?;
            println!("Running process names:\n{result}");
            Ok(result)
        }
        Action::UiaSnapshot => {
            let snapshot = platform::enumerate_foreground()?;
            let summary = snapshot.summary().chars().take(12_000).collect::<String>();
            println!("{summary}");
            *ui_snapshot = Some(snapshot);
            Ok(summary)
        }
        Action::UiaInvoke { control_id } => {
            let snapshot = ui_snapshot
                .as_ref()
                .context("call uia_snapshot before invoking a control")?;
            let control = snapshot
                .controls
                .iter()
                .find(|control| control.id == control_id)
                .with_context(|| {
                    format!("control ID {control_id} is not in the latest snapshot")
                })?;
            anyhow::ensure!(
                control.can_invoke,
                "selected UI control does not support Invoke"
            );
            anyhow::ensure!(
                task.to_lowercase().contains(&control.name.to_lowercase()),
                "the selected control name must be present in the user's task"
            );
            println!(
                "Target: {} [{}] in {}",
                clean(&control.name),
                clean(&control.control_type),
                clean(&snapshot.window_name)
            );
            let approval = request_apply(&format!(
                "Invoke UI control\nWindow: {}\nControl: {} [{}]\nID: {control_id}",
                snapshot.window_name, control.name, control.control_type
            ))?;
            platform::invoke(snapshot, control_id, &approval)?;
            Ok(format!("Invoked UI control {}.", clean(&control.name)))
        }
        Action::UiaSetValue { control_id, value } => {
            let snapshot = ui_snapshot
                .as_ref()
                .context("call uia_snapshot before setting a control value")?;
            let control = snapshot
                .controls
                .iter()
                .find(|control| control.id == control_id)
                .with_context(|| {
                    format!("control ID {control_id} is not in the latest snapshot")
                })?;
            anyhow::ensure!(
                control.can_set_value,
                "selected UI control does not support Value"
            );
            anyhow::ensure!(
                task.to_lowercase().contains(&control.name.to_lowercase()),
                "the selected control name must be present in the user's task"
            );
            anyhow::ensure!(
                task.to_lowercase().contains(&value.to_lowercase()),
                "the exact value must be present in the user's task"
            );
            println!(
                "Target: {} [{}] in {}\nExact value: {}",
                clean(&control.name),
                clean(&control.control_type),
                clean(&snapshot.window_name),
                clean(&value)
            );
            let approval = request_apply(&format!(
                "Set UI control value\nWindow: {}\nControl: {} [{}]\nID: {control_id}\nExact value: {value}",
                snapshot.window_name, control.name, control.control_type
            ))?;
            platform::set_value(snapshot, control_id, &value, &approval)?;
            Ok(format!("Set UI control {}.", clean(&control.name)))
        }
        Action::FilesRenamePrefix { path, prefix } => {
            tasks::run_file_task(FileTask::RenamePrefix { path, prefix })?;
            Ok("Rename operation completed or was declined; the local file task displayed the outcome.".into())
        }
        Action::FilesSortByType { path } => {
            tasks::run_file_task(FileTask::SortByType { path })?;
            Ok("Sort operation completed or was declined; the local file task displayed the outcome.".into())
        }
        Action::FilesZip {
            source,
            destination,
        } => {
            tasks::run_file_task(FileTask::Zip {
                source,
                destination,
            })?;
            Ok("Archive operation completed or was declined; the local file task displayed the outcome.".into())
        }
        Action::OfficeTotals {
            source,
            destination,
        } => {
            tasks::run_office_spreadsheet_task(tasks::OfficeSpreadsheetTask::Totals {
                source,
                destination,
            })?;
            Ok("CSV totals output was created after local approval.".into())
        }
        Action::OfficeCopyTable {
            source,
            destination,
        } => {
            tasks::run_office_spreadsheet_task(tasks::OfficeSpreadsheetTask::CopyTable {
                source,
                destination,
            })?;
            Ok("CSV table copy output was created after local approval.".into())
        }
        Action::OfficeEditHeading {
            source,
            destination,
            replacement,
        } => {
            tasks::edit_first_heading(&source, &destination, &replacement)?;
            Ok("The edited text copy was created after local approval.".into())
        }
        Action::OfficeExportPdf {
            source,
            destination,
        } => {
            tasks::export_text_pdf(&source, &destination)?;
            Ok("The text PDF was created after local approval.".into())
        }
        Action::WebCatalogSearch { fixture, query } => {
            let result = tasks::web::search_local_catalog(&fixture, &query)?;
            let output = serde_json::to_string_pretty(&result)?;
            let bounded = output.chars().take(8_000).collect::<String>();
            println!("Local mock catalog result (no website accessed):\n{bounded}");
            Ok(bounded)
        }
        Action::WebPrepareForm { fixture, values } => {
            let values = values
                .as_object()
                .context("validated mock form values are not an object")?;
            let prepared = tasks::web::prepare_local_form(&fixture, values)?;
            let output = serde_json::to_string_pretty(&prepared)?;
            let bounded = output.chars().take(8_000).collect::<String>();
            println!("Prepared local mock values (not submitted):\n{bounded}");
            Ok(bounded)
        }
        Action::WebInspectDownload {
            fixture,
            expected_name,
        } => {
            let result = tasks::web::describe_local_download(&fixture, &expected_name)?;
            println!("{result}");
            Ok(result)
        }
        Action::WebExportPrices {
            source,
            destination,
        } => {
            tasks::web::collect_local_prices_csv(&source, &destination)?;
            Ok("Local mock price CSV was created after preview and exact typed APPLY; no website was accessed.".into())
        }
        Action::BrowserTabs => {
            browser::list_tabs().await?;
            Ok("Browser tabs were listed locally.".into())
        }
        Action::BrowserSnapshot { index } => {
            browser::snapshot(index).await?;
            Ok("Browser page snapshot was shown locally.".into())
        }
        Action::OpenApp { name } => {
            let request = format!("open {name}");
            match platform::open_from_task(&request)? {
                Some(_) => Ok(format!("Opened {name} locally.")),
                None => anyhow::bail!("Could not find an installed app or known site named {name}"),
            }
        }
        Action::WindowRect => platform::foreground_rect_summary(),
        Action::PointerClick { x, y, button } => platform::pointer_click(control, x, y, &button),
        Action::PointerDrag { x1, y1, x2, y2 } => platform::pointer_drag(control, x1, y1, x2, y2),
        Action::DrawStrokes { strokes } => platform::draw_strokes(control, &strokes),
        Action::KeyboardType { text } => platform::type_text(control, &text),
        Action::KeyboardKey { combo } => platform::press_combo(control, &combo),
    }
}

fn request_apply(preview: &str) -> Result<String> {
    if let Some(approved) = crate::island::gui_confirm("Confirm UI action", preview)? {
        anyhow::ensure!(approved, "UI action cancelled");
        return Ok("APPLY".to_owned());
    }
    print!("Type APPLY to confirm this UI action (anything else cancels): ");
    io::stdout().flush()?;
    let mut approval = String::new();
    io::stdin().read_line(&mut approval)?;
    Ok(approval.trim().to_owned())
}
fn print_final_text(interaction: &Value) {
    let text = interaction
        .get("steps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|step| step.get("type").and_then(Value::as_str) == Some("model_output"))
        .flat_map(|step| {
            step.get("content")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
        .filter_map(|part| part.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join(" ");
    if !text.is_empty() {
        println!("{text}");
    }
}

fn clean(value: &str) -> String {
    value
        .chars()
        .map(|ch| if ch.is_control() { '�' } else { ch })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{path_is_explicit, task_mentions_browser, task_requests_running_processes};

    #[test]
    fn requires_complete_path_boundaries() {
        assert!(path_is_explicit(
            r#"Please inspect "c:\work\files""#,
            r"c:\work\files"
        ));
        assert!(!path_is_explicit(
            r"Inspect c:\work\files\private",
            r"c:\work\files"
        ));
        assert!(!path_is_explicit(r"Inspect c:\work\files", r"c:\work\file"));
    }

    #[test]
    fn recognizes_natural_process_and_browser_requests() {
        assert!(task_requests_running_processes("what's running right now"));
        assert!(task_requests_running_processes("check my processes"));
        assert!(task_requests_running_processes("list open apps"));
        assert!(!task_requests_running_processes("create a new note"));

        assert!(task_mentions_browser("what's open in chrome"));
        assert!(task_mentions_browser("show brave tabs"));
        assert!(!task_mentions_browser("search files on my desktop"));
    }
}
