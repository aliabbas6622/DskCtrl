use crate::logging::record;
use anyhow::{Context, Result};
use clap::Subcommand;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

const MAX_TREE_DEPTH: usize = 64;
const MAX_TREE_FILES: usize = 50_000;

#[derive(Subcommand)]
pub(crate) enum FileTask {
    /// List the largest files below a folder.
    Largest {
        path: PathBuf,
        #[arg(long, default_value_t = 10)]
        count: usize,
    },
    /// Find matching UTF-8 text files below a path.
    FindText { path: PathBuf, query: String },
    /// Rename every direct file by adding the given prefix.
    RenamePrefix { path: PathBuf, prefix: String },
    /// Move direct files into folders named by file type.
    SortByType { path: PathBuf },
    /// Zip a folder using Windows tar.exe.
    Zip {
        source: PathBuf,
        destination: PathBuf,
    },
}

struct Traversal {
    files: Vec<PathBuf>,
    skipped: usize,
}

fn collect_files(root: &Path) -> Result<Traversal> {
    let mut files = Vec::new();
    let mut skipped = 0usize;
    let mut pending = vec![(root.to_path_buf(), 0usize)];
    while let Some((folder, depth)) = pending.pop() {
        if depth > MAX_TREE_DEPTH || files.len() >= MAX_TREE_FILES {
            skipped += 1;
            continue;
        }
        for entry in
            fs::read_dir(&folder).with_context(|| format!("read folder {}", folder.display()))?
        {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                if entry.file_name() == ".dynamo-backups" {
                    skipped += 1;
                } else {
                    pending.push((entry.path(), depth + 1));
                }
            } else if kind.is_file() {
                if files.len() >= MAX_TREE_FILES {
                    skipped += 1;
                } else {
                    files.push(entry.path());
                }
            }
        }
    }
    Ok(Traversal { files, skipped })
}

pub(crate) fn run(task: FileTask) -> Result<()> {
    match task {
        FileTask::Largest { path, count } => largest(&path, count),
        FileTask::FindText { path, query } => find_text(&path, &query),
        FileTask::RenamePrefix { path, prefix } => rename_prefix(&path, &prefix),
        FileTask::SortByType { path } => sort_by_type(&path),
        FileTask::Zip {
            source,
            destination,
        } => zip_folder(&source, &destination),
    }
}

fn largest(path: &Path, count: usize) -> Result<()> {
    let started = Instant::now();
    let root = path
        .canonicalize()
        .with_context(|| format!("open {}", path.display()))?;
    anyhow::ensure!(root.is_dir(), "path must be a folder: {}", root.display());
    let traversal = collect_files(&root)?;
    let mut files = traversal
        .files
        .into_iter()
        .filter_map(|path| fs::metadata(&path).ok().map(|meta| (path, meta.len())))
        .collect::<Vec<_>>();
    files.sort_by(|a, b| b.1.cmp(&a.1));
    let shown = files.len().min(count.min(100));
    for (path, bytes) in files.iter().take(shown) {
        println!("{bytes:>12}  {}", path.display());
    }
    if traversal.skipped > 0 {
        println!(
            "Skipped {} backup/deep/over-limit folders or entries.",
            traversal.skipped
        );
    }
    record(
        "files-largest",
        started,
        "ok",
        &format!("results={shown};skipped={}", traversal.skipped),
    )
}

fn find_text(path: &Path, query: &str) -> Result<()> {
    let started = Instant::now();
    anyhow::ensure!(!query.is_empty(), "search text cannot be empty");
    let root = path
        .canonicalize()
        .with_context(|| format!("open {}", path.display()))?;
    let (files, mut skipped) = if root.is_file() {
        (vec![root], 0usize)
    } else {
        let traversal = collect_files(&root)?;
        (traversal.files, traversal.skipped)
    };
    let needle = query.to_lowercase();
    let mut matches = 0usize;
    for file in files {
        let Ok(meta) = fs::metadata(&file) else {
            skipped += 1;
            continue;
        };
        if meta.len() > 8 * 1024 * 1024 {
            skipped += 1;
            continue;
        }
        let Ok(text) = fs::read_to_string(&file) else {
            skipped += 1;
            continue;
        };
        let lines = text
            .lines()
            .enumerate()
            .filter(|(_, line)| line.to_lowercase().contains(&needle))
            .map(|(line, _)| (line + 1).to_string())
            .collect::<Vec<_>>();
        if !lines.is_empty() {
            matches += lines.len();
            println!("{}:{}", file.display(), lines.join(","));
        }
    }
    if skipped > 0 {
        println!("Skipped {skipped} backup, deep, oversized, unreadable, or non-UTF-8 entries.");
    }
    record(
        "files-find-text",
        started,
        "ok",
        &format!("matches={matches};skipped={skipped}"),
    )
}

fn direct_files(folder: &Path) -> Result<Vec<PathBuf>> {
    let entries = fs::read_dir(folder)
        .with_context(|| format!("read folder {}", folder.display()))?
        .collect::<std::io::Result<Vec<_>>>()?;
    let mut files = Vec::new();
    for entry in entries {
        if entry.file_name() != ".dynamo-backups" && entry.file_type()?.is_file() {
            files.push(entry.path());
        }
    }
    files.sort();
    Ok(files)
}

fn unique_stamp() -> String {
    format!(
        "{}-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default(),
        std::process::id()
    )
}

fn confirm_exact(action: &str, details: &[String]) -> Result<bool> {
    let preview = format!("{action}\n{}", details.join("\n"));
    if let Some(approved) = crate::island::gui_confirm("Confirm file action", &preview)? {
        return Ok(approved);
    }
    println!("Approval required for {action}.");
    for detail in details {
        println!("  {detail}");
    }

    print!("Type APPLY to approve these exact paths: ");
    io::stdout().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    if answer.trim() == "APPLY" {
        Ok(true)
    } else {
        println!("Cancelled; no files changed.");
        Ok(false)
    }
}

type Plan = (PathBuf, PathBuf, PathBuf);

fn backup_file(source: &Path, backup: &Path) -> Result<()> {
    let mut input =
        File::open(source).with_context(|| format!("open source {}", source.display()))?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(backup)
        .with_context(|| format!("create new backup {}", backup.display()))?;
    io::copy(&mut input, &mut output)?;
    output.flush()?;
    Ok(())
}

fn apply_moves(root: &Path, plans: &[Plan], action: &str) -> Result<bool> {
    if plans.is_empty() {
        println!("No files need changes.");
        return Ok(true);
    }
    // Revalidate both sides immediately before asking and again after approval.
    for (source, destination, backup) in plans {
        anyhow::ensure!(
            source.is_file(),
            "source disappeared or is not a file: {}",
            source.display()
        );
        anyhow::ensure!(
            !destination.exists(),
            "destination already exists: {}",
            destination.display()
        );
        anyhow::ensure!(
            !backup.exists(),
            "backup path already exists: {}",
            backup.display()
        );
        if let Some(parent) = destination.parent() {
            anyhow::ensure!(
                !parent.exists() || parent.is_dir(),
                "destination parent exists but is not a folder: {}",
                parent.display()
            );
        }
        anyhow::ensure!(
            source.starts_with(root),
            "source escapes approved folder: {}",
            source.display()
        );
        anyhow::ensure!(
            destination.starts_with(root),
            "destination escapes approved folder: {}",
            destination.display()
        );
        anyhow::ensure!(
            backup.starts_with(root),
            "backup escapes approved folder: {}",
            backup.display()
        );
    }
    let details = plans
        .iter()
        .map(|(source, destination, backup)| {
            format!(
                "{} -> {}; backup: {}",
                source.display(),
                destination.display(),
                backup.display()
            )
        })
        .collect::<Vec<_>>();
    if !confirm_exact(action, &details)? {
        return Ok(false);
    }
    for (source, destination, backup) in plans {
        anyhow::ensure!(
            source.is_file(),
            "source changed before apply: {}",
            source.display()
        );
        anyhow::ensure!(
            !destination.exists(),
            "destination appeared before apply: {}",
            destination.display()
        );
        anyhow::ensure!(
            !backup.exists(),
            "backup appeared before apply: {}",
            backup.display()
        );
    }
    let backup_dir = plans[0].2.parent().context("backup path has no parent")?;
    if let Some(parent) = backup_dir.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("create backup root {}", parent.display()))?;
    }
    fs::create_dir(backup_dir)
        .with_context(|| format!("create unique backup folder {}", backup_dir.display()))?;
    let mut backed_up = Vec::new();
    for (source, _, backup) in plans {
        if let Some(parent) = backup.parent() {
            fs::create_dir_all(parent)?;
        }
        backup_file(source, backup)?;
        backed_up.push(backup.clone());
    }
    anyhow::ensure!(
        backed_up.len() == plans.len(),
        "not all sources were backed up"
    );

    let mut completed: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (source, destination, _) in plans {
        if destination.exists() {
            return rollback_moves(
                completed,
                anyhow::anyhow!(
                    "destination appeared during apply: {}",
                    destination.display()
                ),
            );
        }
        if let Some(parent) = destination.parent() {
            if let Err(error) = fs::create_dir_all(parent) {
                return rollback_moves(completed, error.into());
            }
        }
        if let Err(error) = fs::rename(source, destination) {
            return rollback_moves(
                completed,
                anyhow::Error::new(error).context(format!(
                    "move {} to {}",
                    source.display(),
                    destination.display()
                )),
            );
        }
        completed.push((source.clone(), destination.clone()));
    }
    println!(
        "Completed {} file changes. Backups: {}",
        completed.len(),
        backup_dir.display()
    );
    Ok(true)
}

fn rollback_moves(completed: Vec<(PathBuf, PathBuf)>, cause: anyhow::Error) -> Result<bool> {
    let mut rollback_errors = Vec::new();
    for (source, destination) in completed.into_iter().rev() {
        if let Err(error) = fs::rename(&destination, &source) {
            rollback_errors.push(format!(
                "{} -> {}: {error}",
                destination.display(),
                source.display()
            ));
        }
    }
    if rollback_errors.is_empty() {
        Err(cause.context("operation failed; prior moves were rolled back"))
    } else {
        Err(cause.context(format!(
            "operation failed and rollback also failed: {}",
            rollback_errors.join("; ")
        )))
    }
}

fn rename_prefix(path: &Path, prefix: &str) -> Result<()> {
    let started = Instant::now();
    anyhow::ensure!(
        !prefix.is_empty() && !prefix.contains(['\\', '/', ':']),
        "prefix must be nonempty and cannot contain path separators"
    );
    let root = path
        .canonicalize()
        .with_context(|| format!("open {}", path.display()))?;
    anyhow::ensure!(root.is_dir(), "path must be a folder: {}", root.display());
    let stamp = unique_stamp();
    let backup_root = root.join(".dynamo-backups").join(&stamp);
    let mut plans = Vec::new();
    for source in direct_files(&root)? {
        let name = source
            .file_name()
            .context("file has no name")?
            .to_string_lossy();
        let destination = root.join(format!("{prefix}{name}"));
        anyhow::ensure!(
            source == destination || !destination.exists(),
            "destination already exists: {}",
            destination.display()
        );
        if source != destination {
            let backup = backup_root.join(source.file_name().unwrap());
            plans.push((source, destination, backup));
        }
    }
    let result = apply_moves(&root, &plans, "batch rename");
    let status = match &result {
        Ok(true) => "ok",
        Ok(false) => "cancelled",
        Err(_) => "error",
    };
    record(
        "files-rename-prefix",
        started,
        status,
        &format!("files={}", plans.len()),
    )?;
    result.map(|_| ())
}

fn sort_by_type(path: &Path) -> Result<()> {
    let started = Instant::now();
    let root = path
        .canonicalize()
        .with_context(|| format!("open {}", path.display()))?;
    anyhow::ensure!(root.is_dir(), "path must be a folder: {}", root.display());
    let stamp = unique_stamp();
    let backup_root = root.join(".dynamo-backups").join(&stamp);
    let mut plans = Vec::new();
    for source in direct_files(&root)? {
        let kind = source
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| !e.is_empty())
            .map(str::to_ascii_lowercase)
            .unwrap_or_else(|| "no_extension".into());
        let destination = root
            .join(kind)
            .join(source.file_name().context("file has no name")?);
        anyhow::ensure!(
            !destination.exists(),
            "destination already exists: {}",
            destination.display()
        );
        let backup = backup_root.join(source.file_name().context("file has no name")?);
        plans.push((source, destination, backup));
    }
    let result = apply_moves(&root, &plans, "sort by file type");
    let status = match &result {
        Ok(true) => "ok",
        Ok(false) => "cancelled",
        Err(_) => "error",
    };
    record(
        "files-sort-by-type",
        started,
        status,
        &format!("files={}", plans.len()),
    )?;
    result.map(|_| ())
}

fn zip_folder(source: &Path, destination: &Path) -> Result<()> {
    let started = Instant::now();
    let root = source
        .canonicalize()
        .with_context(|| format!("open {}", source.display()))?;
    anyhow::ensure!(root.is_dir(), "source must be a folder: {}", root.display());
    let parent = destination
        .parent()
        .context("zip destination must include a parent folder")?
        .canonicalize()
        .with_context(|| "zip destination parent must already exist")?;
    let name = destination
        .file_name()
        .context("zip destination must include a file name")?;
    let output = parent.join(name);
    anyhow::ensure!(
        output
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip")),
        "destination must use the .zip extension"
    );
    anyhow::ensure!(
        !output.exists(),
        "destination already exists: {}",
        output.display()
    );
    anyhow::ensure!(
        !output.starts_with(&root),
        "zip destination cannot be inside the source folder"
    );
    let source_parent = root.parent().context("source folder has no parent")?;
    let folder_name = root.file_name().context("source folder has no name")?;
    let command = format!(
        "tar.exe -a -c -f \"{}\" -C \"{}\" -- \"{}\"",
        output.display(),
        source_parent.display(),
        folder_name.to_string_lossy()
    );
    let approved = confirm_exact(
        "zip creation",
        &[format!(
            "create {}; source: {}; {command}",
            output.display(),
            root.display()
        )],
    )?;
    if !approved {
        record("files-zip", started, "cancelled", "approval declined")?;
        return Ok(());
    }
    let windir = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let tar = windir.join("System32").join("tar.exe");
    let result = Command::new(&tar)
        .args(["-a", "-c", "-f"])
        .arg(&output)
        .arg("-C")
        .arg(source_parent)
        .arg("--")
        .arg(folder_name)
        .output()
        .with_context(|| format!("run {}", tar.display()));
    let result = match result {
        Ok(result) if result.status.success() => result,
        Ok(result) => {
            let cleanup = if output.exists() {
                fs::remove_file(&output)
                    .with_context(|| format!("remove partial archive {}", output.display()))
            } else {
                Ok(())
            };
            let _ = record("files-zip", started, "error", "tar failed");
            if let Err(cleanup_error) = cleanup {
                anyhow::bail!(
                    "tar.exe failed with {}; cleanup also failed: {cleanup_error:#}",
                    result.status
                );
            }
            anyhow::bail!(
                "tar.exe failed with {}; partial archive removed",
                result.status
            );
        }
        Err(error) => {
            let _ = record("files-zip", started, "error", &format!("{error:#}"));
            return Err(error);
        }
    };
    let _ = result;
    println!("Created {}", output.display());
    record("files-zip", started, "ok", "archive created")
}
