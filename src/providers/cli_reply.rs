//! One-turn text replies through installed provider CLIs.
//!
//! These commands use the CLI's existing sign-in and request a planning or
//! text-only mode. They do not execute DYNAMO tool calls.

use super::discover_cli_providers;
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{process::Stdio, time::Duration};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

const OUTPUT_LIMIT: u64 = 2 * 1024 * 1024;

pub(crate) async fn ask(provider: &str, prompt: &str, model: Option<&str>) -> Result<()> {
    ensure!(!prompt.trim().is_empty(), "prompt cannot be empty");
    ensure!(prompt.len() <= 16_000, "prompt exceeds 16 KB");
    let provider = provider.to_ascii_lowercase();
    let id = match provider.as_str() {
        "codex" | "chatgpt" => "codex",
        "claude-code" | "claude" => "claude-code",
        "antigravity" | "agy" => "antigravity",
        "opencode" => "opencode",
        _ => bail!("choose codex, claude-code, antigravity, or opencode"),
    };
    let status = discover_cli_providers()
        .into_iter()
        .find(|status| status.id == id)
        .context("provider descriptor missing")?;
    let executable = status
        .path
        .with_context(|| format!("{} CLI was not found on PATH", status.label))?;
    let mut command = tokio::process::Command::new(&executable);
    command.kill_on_drop(true);
    #[cfg(windows)]
    {
        command.creation_flags(0x0800_0000);
    }
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let stdin_prompt = match id {
        "codex" => {
            command.args([
                "exec",
                "--ephemeral",
                "--sandbox",
                "read-only",
                "--skip-git-repo-check",
                "--json",
            ]);
            if let Some(model) = model {
                command.args(["--model", model]);
            }
            command.arg("-");
            true
        }
        "claude-code" => {
            command.args(["-p", "--tools", "", "--output-format", "json"]);
            if let Some(model) = model {
                command.args(["--model", model]);
            }
            true
        }
        "antigravity" => {
            command.args([
                "--mode",
                "plan",
                "--output-format",
                "json",
                "--print-timeout",
                "90s",
            ]);
            if let Some(model) = model {
                command.args(["--model", model]);
            }
            command.args(["--print", prompt]);
            false
        }
        "opencode" => {
            command.args(["run", "--agent", "plan", "--format", "json"]);
            if let Some(model) = model {
                command.args(["--model", model]);
            }
            command.arg(prompt);
            false
        }
        _ => unreachable!(),
    };
    command.stdin(if stdin_prompt {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    let mut child = command
        .spawn()
        .with_context(|| format!("start {}", executable.display()))?;
    let stdout = child.stdout.take().context("capture provider stdout")?;
    let stderr = child.stderr.take().context("capture provider stderr")?;
    let stdin = child.stdin.take();
    let work = async {
        let write = async {
            if let Some(mut input) = stdin {
                input
                    .write_all(prompt.as_bytes())
                    .await
                    .context("write provider prompt")?;
            }
            Ok::<_, anyhow::Error>(())
        };
        let (_, out, err) = tokio::try_join!(write, read_limited(stdout), read_limited(stderr))?;
        let status = child.wait().await.context("wait for provider CLI")?;
        Ok::<_, anyhow::Error>((status, out, err))
    };
    let (status, out, _) = tokio::time::timeout(Duration::from_secs(120), work)
        .await
        .context("provider CLI timed out after 120 seconds")??;
    ensure!(
        status.success(),
        "{} CLI exited with {status}; check its sign-in in its own terminal",
        status_label(id)
    );
    let output = String::from_utf8(out).context("provider returned invalid UTF-8")?;
    let reply = parse_reply(id, &output)?;
    ensure!(!reply.trim().is_empty(), "provider returned an empty reply");
    println!(
        "{}",
        reply
            .chars()
            .map(|c| if c.is_control() && c != '\n' && c != '\t' {
                ' '
            } else {
                c
            })
            .collect::<String>()
    );
    Ok(())
}

async fn read_limited<R: AsyncRead + Unpin>(reader: R) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take(OUTPUT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .await
        .context("read provider output")?;
    ensure!(
        bytes.len() as u64 <= OUTPUT_LIMIT,
        "provider output exceeded 2 MB"
    );
    Ok(bytes)
}

fn parse_reply(id: &str, output: &str) -> Result<String> {
    match id {
        "claude-code" | "antigravity" => {
            let value: Value = serde_json::from_str(output).context("parse provider JSON reply")?;
            if id == "antigravity" {
                ensure!(
                    value.get("status").and_then(Value::as_str) == Some("SUCCESS"),
                    "Antigravity did not complete the request"
                );
            } else {
                ensure!(
                    value.get("is_error").and_then(Value::as_bool) != Some(true),
                    "Claude Code reported an error"
                );
            }
            value
                .get(if id == "antigravity" {
                    "response"
                } else {
                    "result"
                })
                .and_then(Value::as_str)
                .map(str::to_owned)
                .context("provider reply has no text")
        }
        "codex" | "opencode" => {
            let mut parts = Vec::new();
            for line in output.lines().filter(|line| !line.trim().is_empty()) {
                let event: Value =
                    serde_json::from_str(line).context("parse provider JSON event")?;
                if id == "codex" {
                    if event.get("type").and_then(Value::as_str) == Some("item.completed")
                        && event.pointer("/item/type").and_then(Value::as_str)
                            == Some("agent_message")
                        && let Some(text) = event.pointer("/item/text").and_then(Value::as_str)
                    {
                        parts.push(text.to_owned());
                    }
                } else if event.get("type").and_then(Value::as_str) == Some("text")
                    && let Some(text) = event.pointer("/part/text").and_then(Value::as_str)
                {
                    parts.push(text.to_owned());
                }
            }
            Ok(parts.join("\n"))
        }
        _ => bail!("unknown CLI provider"),
    }
}

fn status_label(id: &str) -> &str {
    id
}
