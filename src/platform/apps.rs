use anyhow::{Context, Result};
use std::{
    collections::HashMap,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};
use uiautomation::UIAutomation;
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{SW_RESTORE, SetForegroundWindow, ShowWindow},
};

#[derive(Clone)]
struct RunningWindow {
    title: String,
    process: String,
    pid: u32,
    hwnd: isize,
}

#[derive(Clone)]
struct Shortcut {
    name: String,
    path: PathBuf,
}

/// Resolve a leading `open <application>` locally. Returns the remaining task
/// text after opening/focusing the app. `None` means this is not a recognized
/// local app request, so the normal agent path may handle it.
pub(crate) fn open_from_task(task: &str) -> Result<Option<String>> {
    let Some((requested, continuation)) = parse_open_request(task) else {
        return Ok(None);
    };

    if let Some(url) = validate_http_url(&requested)? {
        Command::new("explorer.exe")
            .arg(url.as_str())
            .spawn()
            .context("open the requested HTTP(S) URL with the default browser")?;
        if !continuation.is_empty() {
            focus_browser_window()?;
        }
        println!("Opened URL locally: {}", url.as_str());
        return Ok(Some(continuation));
    }

    let running = running_windows()?;
    let shortcuts = installed_shortcuts();
    if let Some(window) = choose_running(&requested, &running)? {
        let handle = window.hwnd;
        unsafe {
            let _ = ShowWindow(HWND(handle as *mut _), SW_RESTORE);
            anyhow::ensure!(
                SetForegroundWindow(HWND(handle as *mut _)).as_bool(),
                "Windows blocked focusing {} (pid {})",
                window.title,
                window.pid
            );
        }
        println!(
            "Focused already-running app: {} ({})",
            window.title, window.process
        );
        return Ok(Some(continuation));
    }

    if let Some(shortcut) = choose_shortcut(&requested, &shortcuts)? {
        Command::new("explorer.exe")
            .arg(&shortcut.path)
            .spawn()
            .with_context(|| format!("launch Start Menu app {}", shortcut.name))?;
        if !continuation.is_empty() {
            focus_launched_window(&requested)?;
        }
        println!("Opened app locally: {}", shortcut.name);
        return Ok(Some(continuation));
    }

    // A small, deterministic set of Windows app aliases covers common built-ins
    // that may not have a Start Menu shortcut on a customized installation.
    if let Some(exe) = builtin_executable(&requested) {
        Command::new(exe)
            .spawn()
            .with_context(|| format!("launch Windows app {exe}"))?;
        if !continuation.is_empty() {
            focus_launched_window(&requested)?;
        }
        println!("Opened app locally: {requested}");
        return Ok(Some(continuation));
    }

    Ok(None)
}

/// Accept only normal web URLs without embedded credentials. The URL is passed
/// as one process argument to Explorer, never interpreted by a shell.
fn validate_http_url(requested: &str) -> Result<Option<reqwest::Url>> {
    let trimmed = requested.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Ok(None);
    }
    let url = reqwest::Url::parse(trimmed).context("parse requested web URL")?;
    anyhow::ensure!(
        matches!(url.scheme(), "http" | "https") && url.host_str().is_some(),
        "only absolute HTTP(S) URLs can be opened"
    );
    anyhow::ensure!(
        url.username().is_empty() && url.password().is_none(),
        "URLs containing embedded credentials are not opened"
    );
    Ok(Some(url))
}

fn focus_browser_window() -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let candidates = running_windows()?
            .into_iter()
            .filter(|window| is_browser_process(&window.process))
            .collect::<Vec<_>>();
        if candidates.len() > 1 {
            anyhow::bail!(
                "the URL opened, but multiple browser windows are available; the follow-up task was not sent to Gemini to avoid targeting the wrong page"
            );
        }
        if let Some(window) = candidates.into_iter().next() {
            let handle = window.hwnd;
            unsafe {
                let _ = ShowWindow(HWND(handle as *mut _), SW_RESTORE);
                anyhow::ensure!(
                    SetForegroundWindow(HWND(handle as *mut _)).as_bool(),
                    "Windows blocked focusing the browser window {}",
                    window.title
                );
            }
            return Ok(());
        }
        if Instant::now() >= deadline {
            anyhow::bail!(
                "opened the URL, but no Chrome, Brave, or Edge window appeared within 8 seconds; the remaining task was not sent to Gemini"
            );
        }
        thread::sleep(Duration::from_millis(150));
    }
}

fn is_browser_process(process: &str) -> bool {
    matches!(
        process.to_ascii_lowercase().as_str(),
        "brave.exe" | "chrome.exe" | "msedge.exe" | "msedge_proxy.exe"
    )
}

/// Wait briefly for a launched app's top-level window before the runner
/// captures UI state for the rest of the task. This avoids handing Gemini the
/// old foreground app while Windows is still starting the requested one.
fn focus_launched_window(requested: &str) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(window) = choose_running(requested, &running_windows()?)? {
            let handle = window.hwnd;
            unsafe {
                let _ = ShowWindow(HWND(handle as *mut _), SW_RESTORE);
                anyhow::ensure!(
                    SetForegroundWindow(HWND(handle as *mut _)).as_bool(),
                    "Windows blocked focusing the newly opened app {}",
                    window.title
                );
            }
            return Ok(());
        }
        if Instant::now() >= deadline {
            anyhow::bail!(
                "launched {requested:?}, but no matching app window appeared within 8 seconds; the remaining task was not sent to Gemini"
            );
        }
        thread::sleep(Duration::from_millis(150));
    }
}

fn parse_open_request(task: &str) -> Option<(String, String)> {
    let trimmed = task.trim();
    let after_open = trimmed.strip_prefix("open ").or_else(|| {
        trimmed
            .get(..5)
            .filter(|head| head.eq_ignore_ascii_case("open "))
            .map(|_| &trimmed[5..])
    })?;
    let after_open = after_open.trim();
    if after_open.is_empty() {
        return None;
    }

    let lower = after_open.to_lowercase();
    let mut split = after_open.len();
    let mut delimiter_len = 0;
    for delimiter in [" and then ", " then ", ", "] {
        if let Some(index) = lower.find(delimiter) {
            if index < split {
                split = index;
                delimiter_len = delimiter.len();
            }
        }
    }
    // A bare `and` is part of common app names (Movies and TV, Mail and
    // Calendar). Split it only when the words after it clearly start a task.
    if let Some(index) = lower.find(" and ") {
        let rest = after_open[index + " and ".len()..].trim_start();
        let first_word = rest.split_whitespace().next().unwrap_or_default();
        if is_task_verb(first_word) && index < split {
            split = index;
            delimiter_len = " and ".len();
        }
    }
    Some((
        after_open[..split].trim().to_owned(),
        after_open[split + delimiter_len..].trim().to_owned(),
    ))
}

fn is_task_verb(word: &str) -> bool {
    [
        "check",
        "click",
        "download",
        "find",
        "go",
        "look",
        "navigate",
        "open",
        "read",
        "search",
        "summarize",
        "tell",
        "type",
        "visit",
    ]
    .iter()
    .any(|verb| word.eq_ignore_ascii_case(verb))
}

fn running_windows() -> Result<Vec<RunningWindow>> {
    let tasklist = Command::new("tasklist.exe")
        .args(["/fo", "csv", "/nh"])
        .output()
        .context("list running application processes")?;
    anyhow::ensure!(
        tasklist.status.success(),
        "tasklist.exe failed while listing running apps: {}",
        String::from_utf8_lossy(&tasklist.stderr).trim()
    );
    let processes = parse_tasklist(&String::from_utf8_lossy(&tasklist.stdout));
    let automation = UIAutomation::new().context("initialize Windows UI Automation")?;
    let root = automation
        .get_root_element()
        .context("enumerate top-level application windows")?;
    let walker = automation
        .create_tree_walker()
        .context("create UIA tree walker")?;
    let mut windows = Vec::new();
    let Ok(mut child) = walker.get_first_child(&root) else {
        return Ok(windows);
    };
    loop {
        let title = child.get_name().unwrap_or_default().trim().to_owned();
        let pid = child.get_process_id().unwrap_or_default();
        let hwnd: isize = child
            .get_native_window_handle()
            .map(Into::into)
            .unwrap_or_default();
        if pid != 0 && hwnd != 0 && !title.is_empty() {
            if let Some(process) = processes.get(&pid) {
                windows.push(RunningWindow {
                    title,
                    process: process.clone(),
                    pid,
                    hwnd,
                });
            }
        }
        match walker.get_next_sibling(&child) {
            Ok(next) => child = next,
            Err(_) => break,
        }
    }
    Ok(windows)
}

fn parse_tasklist(output: &str) -> HashMap<u32, String> {
    output
        .lines()
        .filter_map(|line| {
            let fields = csv_fields(line);
            let process = fields.first()?.trim().to_owned();
            let pid = fields.get(1)?.trim().parse().ok()?;
            Some((pid, process))
        })
        .collect()
}

fn csv_fields(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => {
                fields.push(std::mem::take(&mut field));
            }
            _ => field.push(ch),
        }
    }
    fields.push(field);
    fields
}

fn choose_running(query: &str, windows: &[RunningWindow]) -> Result<Option<RunningWindow>> {
    let query = normalize(query);
    let mut ranked = windows
        .iter()
        .filter_map(|window| {
            let process = normalize(
                Path::new(&window.process)
                    .file_stem()
                    .unwrap_or_else(|| OsStr::new(&window.process))
                    .to_string_lossy()
                    .as_ref(),
            );
            let title = normalize(&window.title);
            let score = match_match_score(&query, &process).max(match_match_score(&query, &title));
            (score > 0).then_some((score, window.clone()))
        })
        .collect::<Vec<_>>();
    ranked.sort_by(|a, b| b.0.cmp(&a.0));
    let Some((best_score, best)) = ranked.first().cloned() else {
        return Ok(None);
    };
    let tied = ranked
        .iter()
        .take_while(|(score, _)| *score == best_score)
        .map(|(_, window)| window)
        .collect::<Vec<_>>();
    let distinct_pids = tied
        .iter()
        .map(|window| window.pid)
        .collect::<std::collections::HashSet<_>>();
    if distinct_pids.len() > 1 {
        let candidates = tied
            .iter()
            .map(|window| format!("{} — {}", window.process, window.title))
            .collect::<Vec<_>>()
            .join("; ");
        anyhow::bail!("more than one open app matches {query:?}: {candidates}");
    }
    Ok(Some(best))
}

fn installed_shortcuts() -> Vec<Shortcut> {
    let roots = [
        std::env::var_os("APPDATA").map(PathBuf::from).map(|path| {
            path.join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
        }),
        std::env::var_os("PROGRAMDATA")
            .map(PathBuf::from)
            .map(|path| {
                path.join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
                    .join("Programs")
            }),
    ];
    let mut entries = Vec::new();
    for root in roots.into_iter().flatten() {
        walk_shortcuts(&root, 0, &mut entries);
    }
    entries.sort_by(|a, b| normalize(&a.name).cmp(&normalize(&b.name)));
    entries.dedup_by(|a, b| normalize(&a.name) == normalize(&b.name));
    entries
}

fn walk_shortcuts(folder: &Path, depth: usize, entries: &mut Vec<Shortcut>) {
    if depth > 5 || entries.len() >= 2_000 {
        return;
    }
    let Ok(children) = fs::read_dir(folder) else {
        return;
    };
    for entry in children.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_shortcuts(&path, depth + 1, entries);
        } else if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
        {
            if let Some(name) = path.file_stem().and_then(OsStr::to_str) {
                entries.push(Shortcut {
                    name: name.to_owned(),
                    path,
                });
            }
        }
    }
}

fn choose_shortcut(query: &str, shortcuts: &[Shortcut]) -> Result<Option<Shortcut>> {
    let query = normalize(query);
    let mut ranked = shortcuts
        .iter()
        .filter_map(|shortcut| {
            let score = match_match_score(&query, &normalize(&shortcut.name));
            (score > 0).then_some((score, shortcut.clone()))
        })
        .collect::<Vec<_>>();
    ranked.sort_by(|a, b| b.0.cmp(&a.0));
    let Some((best_score, best)) = ranked.first().cloned() else {
        return Ok(None);
    };
    if ranked.get(1).is_some_and(|(score, _)| *score == best_score) {
        let candidates = ranked
            .iter()
            .take_while(|(score, _)| *score == best_score)
            .map(|(_, shortcut)| shortcut.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        anyhow::bail!("more than one installed app matches {query:?}: {candidates}");
    }
    Ok(Some(best))
}

fn match_match_score(query: &str, candidate: &str) -> u8 {
    if query.is_empty() || candidate.is_empty() {
        return 0;
    }
    if query == candidate {
        100
    } else if candidate.starts_with(query) {
        70
    } else if candidate.contains(query) {
        45
    } else {
        0
    }
}

fn normalize(value: &str) -> String {
    value
        .chars()
        .flat_map(char::to_lowercase)
        .map(|ch| if ch.is_alphanumeric() { ch } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn builtin_executable(query: &str) -> Option<&'static str> {
    match normalize(query).as_str() {
        "calculator" | "calc" => Some("calc.exe"),
        "notepad" => Some("notepad.exe"),
        "paint" | "mspaint" => Some("mspaint.exe"),
        "file explorer" | "explorer" => Some("explorer.exe"),
        _ => None,
    }
}
