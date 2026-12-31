use std::{
    env, fs,
    io::{Read, Write},
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

const MAX_BYTES: usize = 96;
const MAX_TRANSCRIPT_CHARS: usize = 72;
static NEXT_FILE: AtomicU64 = AtomicU64::new(0);
static LIVE_TRANSCRIPT: Mutex<String> = Mutex::new(String::new());

/// Update the ephemeral in-memory live transcript shown beneath the island while listening.
pub(crate) fn publish_transcript(text: &str) {
    let cleaned = text
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let clipped = if cleaned.chars().count() > MAX_TRANSCRIPT_CHARS {
        let tail = cleaned
            .chars()
            .rev()
            .take(MAX_TRANSCRIPT_CHARS.saturating_sub(1))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<String>();
        format!("…{tail}")
    } else {
        cleaned
    };
    if let Ok(mut slot) = LIVE_TRANSCRIPT.lock() {
        *slot = clipped;
    }
}

pub(crate) fn clear_transcript() {
    if let Ok(mut slot) = LIVE_TRANSCRIPT.lock() {
        slot.clear();
    }
}

pub(crate) fn read_transcript() -> String {
    LIVE_TRANSCRIPT
        .lock()
        .map(|slot| slot.clone())
        .unwrap_or_default()
}

fn status_path() -> Option<PathBuf> {
    let local = env::var_os("LOCALAPPDATA")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join("AppData").join("Local"))
        })?;
    Some(local.join("Dynamo").join("island-status.txt"))
}

fn bounded_status(status: &str) -> String {
    status
        .chars()
        .filter(|c| c.is_ascii_graphic() || *c == ' ')
        .take(MAX_BYTES)
        .collect::<String>()
        .trim()
        .to_owned()
}

pub(crate) fn read_status() -> String {
    let mut bytes = Vec::new();
    let read = status_path()
        .and_then(|path| fs::File::open(path).ok())
        .and_then(|file| file.take(MAX_BYTES as u64).read_to_end(&mut bytes).ok());
    if read.is_none() {
        return "Idle".into();
    }
    let status = bounded_status(&String::from_utf8_lossy(&bytes));
    if status.is_empty() {
        "Idle".into()
    } else {
        status
    }
}

// Only publish short, generic activity labels. Callers must not include task content.
pub(crate) fn publish_status(status: &str) {
    let Some(path) = status_path() else { return };
    let Some(dir) = path.parent() else { return };
    if fs::create_dir_all(dir).is_err() {
        return;
    }
    let value = bounded_status(status);
    let value = if value.is_empty() { "Idle" } else { &value };
    let serial = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
    let temp = dir.join(format!("island-status-{}-{serial}.tmp", std::process::id()));
    let Ok(mut file) = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
    else {
        return;
    };
    let written = file.write_all(value.as_bytes()).is_ok();
    drop(file);
    if !written || fs::rename(&temp, path).is_err() {
        let _ = fs::remove_file(temp);
    }
}
