use anyhow::{Context, Result, bail, ensure};
use std::{
    env,
    io::Read,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const DEFAULT_FINDX_EXE: &str =
    r"C:\Users\aliab\OneDrive\Desktop\Findx\findx\target\release\findx.exe";
const RESULT_LIMIT: usize = 10;
const MAX_QUERY_CHARS: usize = 2_000;
const SEARCH_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_OUTPUT_BYTES: usize = 16 * 1024;

/// Run FindX's local CLI with its per-user index and a fixed result limit.
/// Returns the command's stdout without interpreting result contents.
pub(crate) fn search(query: &str) -> Result<String> {
    let query = query.trim();
    ensure!(!query.is_empty(), "FindX query cannot be empty");
    ensure!(
        query.chars().count() <= MAX_QUERY_CHARS,
        "FindX query exceeds {MAX_QUERY_CHARS} characters"
    );

    let exe = env::var_os("DYNAMO_FINDX_EXE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_FINDX_EXE));
    ensure!(
        exe.is_file(),
        "FindX CLI was not found at {}; set DYNAMO_FINDX_EXE to findx.exe",
        exe.display()
    );

    let local_app_data = env::var_os("LOCALAPPDATA")
        .context("LOCALAPPDATA is not set; cannot locate the FindX index")?;
    let data_dir = PathBuf::from(local_app_data).join("FindX");
    let database = data_dir.join("findx.sqlite3");
    let tantivy_meta = data_dir.join("tantivy").join("meta.json");
    ensure!(
        database.is_file() && tantivy_meta.is_file(),
        "FindX index was not found in {}; index a folder with FindX first",
        data_dir.display()
    );

    let mut cmd = Command::new(&exe);
    cmd.arg("search")
        .arg(query)
        .arg("--limit")
        .arg(RESULT_LIMIT.to_string())
        .env("FINDX_DATA_DIR", &data_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd
        .spawn()
        .with_context(|| format!("start FindX CLI at {}", exe.display()))?;

    let stdout = child.stdout.take().context("capture FindX stdout")?;
    let stderr = child.stderr.take().context("capture FindX stderr")?;
    let stdout_reader = thread::spawn(move || read_capped(stdout, MAX_OUTPUT_BYTES));
    let stderr_reader = thread::spawn(move || read_capped(stderr, MAX_OUTPUT_BYTES));
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().context("wait for FindX CLI")? {
            break status;
        }
        if started.elapsed() >= SEARCH_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_reader.join();
            let _ = stderr_reader.join();
            bail!("FindX search exceeded the 20 second timeout and was stopped");
        }
        thread::sleep(Duration::from_millis(50));
    };
    let (stdout, stdout_truncated) = stdout_reader
        .join()
        .map_err(|_| anyhow::anyhow!("FindX stdout reader stopped unexpectedly"))??;
    let (stderr, stderr_truncated) = stderr_reader
        .join()
        .map_err(|_| anyhow::anyhow!("FindX stderr reader stopped unexpectedly"))??;

    if !status.success() {
        let stderr = safe_output(&stderr);
        let stderr = stderr.trim();
        if stderr.is_empty() {
            bail!("FindX search exited with status {status}");
        }
        bail!("FindX search failed: {stderr}");
    }
    let mut text = safe_output(&stdout);
    if stdout_truncated {
        text.push_str("\n[FindX output truncated]");
    }
    if stderr_truncated {
        text.push_str("\n[FindX stderr truncated]");
    }
    Ok(text)
}

fn read_capped<R: Read>(mut reader: R, cap: usize) -> Result<(Vec<u8>, bool)> {
    let mut saved = Vec::with_capacity(cap);
    let mut buffer = [0u8; 4096];
    let mut truncated = false;
    loop {
        let count = reader.read(&mut buffer).context("read FindX output")?;
        if count == 0 {
            break;
        }
        let remaining = cap.saturating_sub(saved.len());
        let keep = remaining.min(count);
        saved.extend_from_slice(&buffer[..keep]);
        truncated |= keep < count;
    }
    Ok((saved, truncated))
}

fn safe_output(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .chars()
        .map(|character| match character {
            '\n' | '\r' | '\t' => character,
            control if control.is_control() => '\u{fffd}',
            printable => printable,
        })
        .collect()
}
