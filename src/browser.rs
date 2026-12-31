use crate::logging::record;
use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    net::IpAddr,
    process::Command,
    time::{Duration, Instant},
};
use tokio_tungstenite::{connect_async, tungstenite::Message};
use uiautomation::{UIAutomation, UIElement, patterns::UISelectionItemPattern, types::ControlType};

#[derive(Debug, Deserialize)]
struct Target {
    #[serde(rename = "type")]
    target_type: String,
    title: String,
    url: String,
    #[serde(rename = "webSocketDebuggerUrl")]
    websocket_url: Option<String>,
}

fn terminal_text(value: &str, max_chars: usize) -> String {
    value
        .chars()
        .take(max_chars)
        .map(|ch| {
            if ch.is_control() && ch != '\n' && ch != '\t' {
                ' '
            } else {
                ch
            }
        })
        .collect()
}

fn cdp_base() -> Result<String> {
    let raw =
        std::env::var("DYNAMO_CDP_URL").unwrap_or_else(|_| "http://127.0.0.1:9222".to_string());
    let mut base = reqwest::Url::parse(&raw).context("parse DYNAMO_CDP_URL")?;
    anyhow::ensure!(base.scheme() == "http", "CDP endpoint must use local HTTP");
    let host = base.host_str().context("CDP endpoint is missing a host")?;
    let loopback = host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
    anyhow::ensure!(loopback, "CDP endpoint must be localhost or a loopback IP");
    base.set_path("/json/list");
    base.set_query(None);
    Ok(base.to_string())
}

fn validate_ws_endpoint(raw: &str) -> Result<()> {
    let url = reqwest::Url::parse(raw).context("parse page debugger URL")?;
    anyhow::ensure!(url.scheme() == "ws", "page debugger URL must use WebSocket");
    let host = url
        .host_str()
        .context("page debugger URL is missing a host")?;
    let loopback = host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
    anyhow::ensure!(
        loopback,
        "page debugger URL must use localhost or a loopback IP"
    );
    Ok(())
}

async fn targets() -> Result<Vec<Target>> {
    let endpoint = cdp_base()?;
    reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()?
        .get(endpoint)
        .send()
        .await
        .context(
            "connect to browser DevTools Protocol; ordinary Chrome/Brave windows do not expose port 9222. Start Chrome or Brave with --remote-debugging-port=9222",
        )?
        .error_for_status()
        .context("CDP target discovery failed")?
        .json::<Vec<Target>>()
        .await
        .context("parse CDP target list")
}

#[derive(Clone)]
struct BrowserWindow {
    app: String,
    title: String,
    root: UIElement,
}

#[derive(Clone)]
struct AccessibleTab {
    app: String,
    window_title: String,
    title: String,
    selected: bool,
    root: UIElement,
}

/// Enumerate browser windows via UIA when the browser wasn't started with CDP.
/// This reads accessibility names only and never changes focus or selection.
fn accessible_browser_tabs() -> Result<Vec<AccessibleTab>> {
    let automation = UIAutomation::new().context("initialize Windows UI Automation")?;
    let desktop = automation
        .get_root_element()
        .context("read desktop UI Automation root")?;
    let walker = automation
        .create_tree_walker()
        .context("create browser UIA tree walker")?;
    let mut pid_cache = HashMap::<u32, String>::new();
    let mut browser_windows = Vec::new();
    if let Ok(mut node) = walker.get_first_child(&desktop) {
        loop {
            if node.get_control_type().ok() == Some(ControlType::Window) {
                let pid = node.get_process_id().unwrap_or_default();
                let process = if let Some(process) = pid_cache.get(&pid) {
                    process.clone()
                } else {
                    let process = process_name(pid).unwrap_or_default();
                    pid_cache.insert(pid, process.clone());
                    process
                };
                if is_browser_process(&process) {
                    let title = clean_ui_text(&node.get_name().unwrap_or_default(), 300);
                    if !title.is_empty() {
                        browser_windows.push(BrowserWindow {
                            app: process,
                            title,
                            root: node.clone(),
                        });
                    }
                }
            }
            match walker.get_next_sibling(&node) {
                Ok(next) => node = next,
                Err(_) => break,
            }
        }
    }
    anyhow::ensure!(
        !browser_windows.is_empty(),
        "no accessible Brave, Chrome, or Edge windows found; start a normal browser window and try again"
    );

    let mut tabs = Vec::new();
    for window in browser_windows {
        let mut visited = 0usize;
        collect_tabs(&walker, &window, &window.root, &mut visited, &mut tabs);
    }
    anyhow::ensure!(
        !tabs.is_empty(),
        "browser windows were found, but their tabs are not exposed through Windows accessibility"
    );
    tabs.truncate(100);
    Ok(tabs)
}

fn collect_tabs(
    walker: &uiautomation::UITreeWalker,
    window: &BrowserWindow,
    node: &UIElement,
    visited: &mut usize,
    output: &mut Vec<AccessibleTab>,
) {
    if *visited >= 3_000 || output.len() >= 100 {
        return;
    }
    *visited += 1;
    if node.get_control_type().ok() == Some(ControlType::TabItem) {
        let title = clean_ui_text(&node.get_name().unwrap_or_default(), 300);
        if !title.is_empty() {
            let selected = node
                .get_pattern::<UISelectionItemPattern>()
                .and_then(|pattern| pattern.is_selected())
                .unwrap_or(false);
            output.push(AccessibleTab {
                app: window.app.clone(),
                window_title: window.title.clone(),
                title,
                selected,
                root: window.root.clone(),
            });
        }
    }
    let Ok(mut child) = walker.get_first_child(node) else {
        return;
    };
    loop {
        collect_tabs(walker, window, &child, visited, output);
        if *visited >= 3_000 || output.len() >= 100 {
            break;
        }
        match walker.get_next_sibling(&child) {
            Ok(next) => child = next,
            Err(_) => break,
        }
    }
}

fn process_name(pid: u32) -> Result<String> {
    anyhow::ensure!(pid != 0, "browser window has no process ID");
    let filter = format!("PID eq {pid}");
    let mut cmd = Command::new("tasklist.exe");
    cmd.args(["/fo", "csv", "/nh", "/fi", filter.as_str()]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let output = cmd
        .output()
        .context("identify browser window process")?;
    anyhow::ensure!(
        output.status.success(),
        "tasklist failed to inspect browser window"
    );
    let line = String::from_utf8_lossy(&output.stdout);
    let process = line
        .lines()
        .next()
        .and_then(|line| line.split(',').next())
        .unwrap_or_default()
        .trim_matches(['"', ' ', '\t'])
        .to_ascii_lowercase();
    Ok(process)
}

fn is_browser_process(process: &str) -> bool {
    matches!(
        process,
        "brave.exe" | "chrome.exe" | "msedge.exe" | "msedge_proxy.exe"
    )
}

fn clean_ui_text(value: &str, max_chars: usize) -> String {
    value
        .chars()
        .take(max_chars)
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .trim()
        .to_owned()
}

fn accessible_page_text(root: &UIElement) -> Result<Option<String>> {
    let automation = UIAutomation::new().context("initialize Windows UI Automation")?;
    let walker = automation
        .create_tree_walker()
        .context("create browser page UIA tree walker")?;
    let mut documents = Vec::new();
    let mut visited = 0;
    collect_documents(&walker, root, &mut visited, &mut documents);
    // Refuse to inspect the browser chrome or guess which of several documents
    // belongs to the selected tab. Chromium usually exposes only the active
    // page's Document subtree; if it does not, the title is all we can report.
    if documents.len() != 1 {
        return Ok(None);
    }
    let mut output = Vec::new();
    let mut seen = HashSet::new();
    let mut visited = 0;
    collect_page_text(&walker, &documents[0], &mut visited, &mut seen, &mut output);
    let text = output.join("\n");
    if text.is_empty() {
        Ok(None)
    } else {
        Ok(Some(text.chars().take(20_000).collect()))
    }
}

fn collect_documents(
    walker: &uiautomation::UITreeWalker,
    node: &UIElement,
    visited: &mut usize,
    output: &mut Vec<UIElement>,
) {
    if *visited >= 5_000 || output.len() >= 2 {
        return;
    }
    *visited += 1;
    if node.get_control_type().ok() == Some(ControlType::Document) {
        output.push(node.clone());
        return;
    }
    let Ok(mut child) = walker.get_first_child(node) else {
        return;
    };
    loop {
        collect_documents(walker, &child, visited, output);
        if *visited >= 5_000 || output.len() >= 2 {
            break;
        }
        match walker.get_next_sibling(&child) {
            Ok(next) => child = next,
            Err(_) => break,
        }
    }
}

fn collect_page_text(
    walker: &uiautomation::UITreeWalker,
    node: &UIElement,
    visited: &mut usize,
    seen: &mut HashSet<String>,
    output: &mut Vec<String>,
) {
    if *visited >= 5_000 || output.len() >= 1_000 {
        return;
    }
    *visited += 1;
    if matches!(
        node.get_control_type().ok(),
        Some(
            ControlType::Text
                | ControlType::Document
                | ControlType::Hyperlink
                | ControlType::ListItem
        )
    ) {
        let name = clean_ui_text(&node.get_name().unwrap_or_default(), 1_000);
        if !name.is_empty() && seen.insert(name.clone()) {
            output.push(name);
        }
    }
    let Ok(mut child) = walker.get_first_child(node) else {
        return;
    };
    loop {
        collect_page_text(walker, &child, visited, seen, output);
        if *visited >= 5_000 || output.len() >= 1_000 {
            break;
        }
        match walker.get_next_sibling(&child) {
            Ok(next) => child = next,
            Err(_) => break,
        }
    }
}

pub async fn list_tabs() -> Result<()> {
    let started = Instant::now();
    let pages = match targets().await {
        Ok(pages) => pages
            .into_iter()
            .filter(|target| target.target_type == "page")
            .take(50)
            .collect::<Vec<_>>(),
        Err(cdp_error) => {
            let tabs = accessible_browser_tabs().map_err(|uia_error| {
                anyhow::anyhow!(
                    "CDP unavailable ({cdp_error:#}); browser UIA fallback failed ({uia_error:#})"
                )
            })?;
            for (index, tab) in tabs.iter().enumerate() {
                println!(
                    "{index}: {}{}\n   {} — {}",
                    tab.title,
                    if tab.selected { " [active]" } else { "" },
                    tab.app,
                    tab.window_title
                );
            }
            return record(
                "browser-tabs",
                started,
                "ok",
                &format!("source=uia;tabs={}", tabs.len()),
            );
        }
    };
    for (index, page) in pages.iter().enumerate() {
        println!(
            "{index}: {}\n   {}",
            terminal_text(&page.title, 300),
            terminal_text(&page.url, 1_000)
        );
    }
    if pages.is_empty() {
        println!("No browser pages are available through the configured CDP endpoint.");
    }
    record(
        "browser-tabs",
        started,
        "ok",
        &format!("pages={}", pages.len()),
    )
}

pub async fn snapshot(index: usize) -> Result<()> {
    let started = Instant::now();
    let pages = match targets().await {
        Ok(pages) => pages
            .into_iter()
            .filter(|target| target.target_type == "page")
            .collect::<Vec<_>>(),
        Err(cdp_error) => {
            let tabs = accessible_browser_tabs().map_err(|uia_error| {
                anyhow::anyhow!(
                    "CDP unavailable ({cdp_error:#}); browser UIA fallback failed ({uia_error:#})"
                )
            })?;
            let tab = tabs.get(index).with_context(|| {
                format!("browser tab index {index} is not present; run `dynamo browser tabs`")
            })?;
            anyhow::ensure!(
                tab.selected,
                "UIA fallback can read only the active tab without switching it; tab {index} is not active. Use CDP for inactive-tab snapshots."
            );
            let page_text = accessible_page_text(&tab.root)?;
            if let Some(text) = &page_text {
                let still_selected = accessible_browser_tabs()?.iter().any(|current| {
                    current.selected
                        && current.app == tab.app
                        && current.window_title == tab.window_title
                        && current.title == tab.title
                });
                anyhow::ensure!(
                    still_selected,
                    "active browser tab changed during UIA snapshot; no page text was returned"
                );
                println!(
                    "Page: {}\nBrowser: {}\nWindow: {}\n\n{}",
                    tab.title, tab.app, tab.window_title, text
                );
            } else {
                println!(
                    "Page: {}\nBrowser: {}\nWindow: {}\nPage body text is unavailable through UI Automation. Start this browser with the optional CDP port to read page text.",
                    tab.title, tab.app, tab.window_title
                );
            }
            return record(
                "browser-snapshot",
                started,
                "ok",
                &format!(
                    "source=uia;tab_index={index};body_chars={}",
                    page_text.as_ref().map_or(0, String::len)
                ),
            );
        }
    };
    let page = pages
        .get(index)
        .with_context(|| format!("page index {index} is not present; run `dynamo browser tabs`"))?;
    let ws_url = page
        .websocket_url
        .as_deref()
        .context("selected page has no WebSocket debugger endpoint")?;
    validate_ws_endpoint(ws_url)?;
    let (mut socket, _) = connect_async(ws_url)
        .await
        .context("connect to selected browser page")?;
    let request = json!({
        "id": 1,
        "method": "Runtime.evaluate",
        "params": {
            "expression": "document.body ? document.body.innerText : ''",
            "returnByValue": true,
            "awaitPromise": true
        }
    });
    socket
        .send(Message::Text(request.to_string().into()))
        .await
        .context("send read-only page snapshot request")?;
    let response = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let message = socket
                .next()
                .await
                .context("browser closed the debugger connection")??;
            if let Message::Text(text) = message {
                let value: Value = serde_json::from_str(&text).context("parse CDP response")?;
                if value.get("id").and_then(Value::as_u64) == Some(1) {
                    break Ok::<Value, anyhow::Error>(value);
                }
            }
        }
    })
    .await
    .context("page snapshot timed out")??;
    let body = response
        .pointer("/result/result/value")
        .and_then(Value::as_str)
        .unwrap_or("");
    let bounded_body = terminal_text(body, 20_000);
    println!(
        "Page: {}\nURL: {}\n\n{}",
        terminal_text(&page.title, 300),
        terminal_text(&page.url, 1_000),
        bounded_body
    );
    record(
        "browser-snapshot",
        started,
        "ok",
        &format!("page_index={index};chars={}", bounded_body.len()),
    )
}
