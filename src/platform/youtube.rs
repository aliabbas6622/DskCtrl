use anyhow::{Context, Result};
use std::{path::PathBuf, process::Command};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Browser {
    Brave,
    Chrome,
    Edge,
    Firefox,
}

fn browser_named(name: &str) -> Option<Browser> {
    let normalized = name.trim().to_ascii_lowercase();
    let normalized = normalized.strip_prefix("the ").unwrap_or(&normalized);
    match normalized {
        "brave" | "brave browser" => Some(Browser::Brave),
        "chrome" | "google chrome" => Some(Browser::Chrome),
        "edge" | "microsoft edge" => Some(Browser::Edge),
        "firefox" | "mozilla firefox" => Some(Browser::Firefox),
        _ => None,
    }
}

/// Recognize a complete local YouTube search request. Preserve the query's
/// original spelling and punctuation when constructing the URL.
fn parse_search(task: &str) -> Option<(Option<Browser>, String)> {
    let mut task = task
        .trim()
        .trim_end_matches(|ch: char| matches!(ch, '.' | '!' | '?'));
    loop {
        let lower_lead = task.to_ascii_lowercase();
        let lead = [
            "can you please ",
            "could you please ",
            "please ",
            "can you ",
            "could you ",
            "go ahead and ",
            "i want you to ",
            "i want to ",
            "just ",
        ]
        .iter()
        .find(|prefix| lower_lead.starts_with(**prefix));
        if let Some(prefix) = lead {
            task = task[prefix.len()..].trim_start();
        } else {
            break;
        }
    }
    let lower = task.to_ascii_lowercase();
    let mut body = task;
    let mut browser = None;
    let mut opened_youtube = false;
    if lower.starts_with("open ") {
        let after_open = &task[5..];
        let lower_after = after_open.to_ascii_lowercase();
        let (index, length) = [" and then ", " and ", " then ", ", "]
            .iter()
            .filter_map(|delimiter| lower_after.find(delimiter).map(|i| (i, delimiter.len())))
            .min_by_key(|(i, _)| *i)?;
        let target = after_open[..index].trim();
        let target_norm = target.to_ascii_lowercase();
        let target_norm = target_norm.strip_prefix("the ").unwrap_or(&target_norm);
        if matches!(target_norm, "youtube" | "you tube") {
            // Direct "open YouTube and search for ..." uses the default browser.
            opened_youtube = true;
            body = after_open[index + length..].trim_start();
        } else {
            browser = Some(browser_named(target)?);
            body = after_open[index + length..].trim_start();
        }
    }
    // Voice transcripts often include an explicit "open YouTube" step.
    let lower_body = body.to_ascii_lowercase();
    for prefix in [
        "open the youtube and then ",
        "open youtube and then ",
        "open the youtube and ",
        "open youtube and ",
    ] {
        if lower_body.starts_with(prefix) {
            body = body[prefix.len()..].trim_start();
            opened_youtube = true;
            break;
        }
    }
    let lower_body = body.to_ascii_lowercase();
    let prefix = [
        "search youtube for ",
        "search on youtube for ",
        "search you tube for ",
        "search on you tube for ",
        "find on youtube ",
        "youtube search for ",
        "search for ",
        "search ",
    ]
    .iter()
    .find(|prefix| lower_body.starts_with(**prefix))?;
    // The generic "search (for)" forms are only accepted after a YouTube step.
    if (*prefix == "search for " || *prefix == "search ") && !opened_youtube {
        return None;
    }
    let mut query = body[prefix.len()..].trim();
    for marker in [
        "song named ",
        "song called ",
        "a song named ",
        "a song called ",
    ] {
        if query.to_ascii_lowercase().starts_with(marker) {
            query = query[marker.len()..].trim_start();
            break;
        }
    }
    let lower_query = query.to_ascii_lowercase();
    for name in [
        "brave browser",
        "google chrome",
        "microsoft edge",
        "mozilla firefox",
        "brave",
        "chrome",
        "edge",
        "firefox",
    ] {
        let suffix = format!(" in {name}");
        if lower_query.ends_with(&suffix) {
            if browser.is_some() {
                return None;
            }
            browser = browser_named(name);
            query = query[..query.len() - suffix.len()].trim_end();
            break;
        }
    }
    if query.len() >= 2
        && ((query.starts_with('"') && query.ends_with('"'))
            || (query.starts_with('\'') && query.ends_with('\'')))
    {
        query = &query[1..query.len() - 1];
    }
    if query.trim().is_empty() || query.chars().count() > 500 || query.chars().any(char::is_control)
    {
        return None;
    }
    Some((browser, query.trim().to_owned()))
}

fn browser_paths(browser: Browser) -> Vec<PathBuf> {
    let relatives: &[&str] = match browser {
        Browser::Brave => &["BraveSoftware/Brave-Browser/Application/brave.exe"],
        Browser::Chrome => &["Google/Chrome/Application/chrome.exe"],
        Browser::Edge => &["Microsoft/Edge/Application/msedge.exe"],
        Browser::Firefox => &["Mozilla Firefox/firefox.exe"],
    };
    ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(std::env::var_os)
        .flat_map(|root| {
            relatives
                .iter()
                .map(move |relative| PathBuf::from(&root).join(relative))
        })
        .collect()
}

pub(crate) fn open_youtube_search(task: &str) -> Result<bool> {
    let Some((browser, query)) = parse_search(task) else {
        return Ok(false);
    };
    let mut url = reqwest::Url::parse("https://www.youtube.com/results")?;
    url.query_pairs_mut().append_pair("search_query", &query);
    if let Some(browser) = browser {
        let executable = browser_paths(browser).into_iter().find(|path| path.is_file())
            .with_context(|| format!("Could not locate the requested {browser:?} browser in its standard installation folders"))?;
        Command::new(&executable)
            .arg(url.as_str())
            .spawn()
            .with_context(|| format!("launch {browser:?}"))?;
    } else {
        Command::new("explorer.exe")
            .arg(url.as_str())
            .spawn()
            .context("open YouTube search in the default browser")?;
    }
    println!("Opened YouTube search locally: {query}");
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{Browser, parse_search};

    #[test]
    fn parses_named_browser_and_query() {
        assert_eq!(
            parse_search(
                "open the Brave browser and then open the YouTube and search for song named Kangna"
            ),
            Some((Some(Browser::Brave), "Kangna".into()))
        );
        assert_eq!(
            parse_search("Open Brave and search YouTube for jazz piano"),
            Some((Some(Browser::Brave), "jazz piano".into()))
        );
        assert_eq!(
            parse_search("search on YouTube for \"café & tea\" in Chrome"),
            Some((Some(Browser::Chrome), "café & tea".into()))
        );
        assert_eq!(
            parse_search("search YouTube for Rust"),
            Some((None, "Rust".into()))
        );
        assert_eq!(
            parse_search("open YouTube and search for song named Kangna."),
            Some((None, "Kangna".into()))
        );
        assert_eq!(
            parse_search("please open the YouTube and search for lo-fi beats"),
            Some((None, "lo-fi beats".into()))
        );
    }

    #[test]
    fn rejects_incomplete_or_unrelated_tasks() {
        assert_eq!(parse_search("open Brave"), None);
        assert_eq!(parse_search("search YouTube for "), None);
        assert_eq!(
            parse_search("open Notepad and search YouTube for music"),
            None
        );
    }
}
