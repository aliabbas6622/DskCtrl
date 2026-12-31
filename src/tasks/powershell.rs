//! Small PowerShell read-only tasks with fixed commands and bounded output.
//!
//! User or model text is never inserted into a PowerShell command. New tasks
//! must be represented as enum variants and mapped to hardcoded scripts here.

use anyhow::{Context, Result, bail, ensure};
use std::{
    io::Read,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const MAX_PROCESS_NAMES: usize = 100;
const MAX_OUTPUT_BYTES: usize = 8_192;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
pub(crate) enum PowerShellTask {
    /// List distinct running process names, without command lines or PIDs.
    ProcessNames { limit: usize },
}

/// Execute one structured, read-only task using a hardcoded command shape.
pub(crate) fn run(task: PowerShellTask) -> Result<String> {
    match task {
        PowerShellTask::ProcessNames { limit } => process_names(limit),
    }
}

fn process_names(limit: usize) -> Result<String> {
    ensure!(
        (1..=MAX_PROCESS_NAMES).contains(&limit),
        "process-name limit must be from 1 to {MAX_PROCESS_NAMES}"
    );
    // `limit` is an already-validated integer; no free-form input enters this
    // fixed, read-only PowerShell pipeline.
    let script = format!(
        "$ErrorActionPreference='Stop'; Get-Process | Sort-Object -Property ProcessName -Unique | Select-Object -First {limit} -ExpandProperty ProcessName"
    );
    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        &script,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd
        .spawn()
        .context("start allowlisted PowerShell process query")?;

    let deadline = Instant::now() + COMMAND_TIMEOUT;
    loop {
        if child
            .try_wait()
            .context("check PowerShell process query")?
            .is_some()
        {
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("PowerShell process query exceeded {COMMAND_TIMEOUT:?}");
        }
        thread::sleep(Duration::from_millis(25));
    }
    let output = child
        .wait_with_output()
        .context("collect PowerShell process query output")?;
    if !output.status.success() {
        let error = terminal_safe(&String::from_utf8_lossy(&output.stderr), 1_000);
        bail!("PowerShell process query failed: {error}");
    }
    ensure!(
        output.stdout.len() <= MAX_OUTPUT_BYTES,
        "PowerShell process query exceeded its output limit"
    );
    let mut names = String::new();
    let reader = output.stdout.as_slice();
    let mut bytes = Vec::with_capacity(output.stdout.len());
    reader
        .take((MAX_OUTPUT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .context("read PowerShell process names")?;
    ensure!(
        bytes.len() <= MAX_OUTPUT_BYTES,
        "PowerShell process query exceeded its output limit"
    );
    names.push_str(&terminal_safe(
        &String::from_utf8_lossy(&bytes),
        MAX_OUTPUT_BYTES,
    ));
    let names = names
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(limit)
        .collect::<Vec<_>>()
        .join("\n");
    Ok(if names.is_empty() {
        "No process names were returned.".to_owned()
    } else {
        names
    })
}

fn terminal_safe(value: &str, max_chars: usize) -> String {
    value
        .chars()
        .take(max_chars)
        .map(|ch| {
            if ch.is_control() && ch != '\n' && ch != '\t' {
                '�'
            } else {
                ch
            }
        })
        .collect()
}
