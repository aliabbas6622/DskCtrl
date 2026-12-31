mod providers;
mod web_cli;

use crate::{
    agent, browser, gemini, logging, platform,
    tasks::{self, FileTask},
};
use anyhow::Result;
use clap::{Parser, Subcommand};
use std::{
    io::{self, Write},
    path::PathBuf,
};

#[derive(Parser)]
#[command(
    name = "dynamo",
    version,
    about = "DYNAMO-OS safe desktop agent",
    subcommand_required = false
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Read and print a bounded snapshot of the foreground window.
    InspectUi {
        #[arg(long, default_value_t = 3)]
        depth: usize,
    },
    /// Send a harmless connectivity prompt to the configured Gemini model.
    GeminiPing,
    /// Ask Gemini for an action plan preview using the foreground UI state.
    Plan { task: String },
    /// Run an allowlisted task with Gemini using the foreground UI state.
    Run { task: String },
    /// Record a local TinyASR voice task, then run the transcript.
    Dictate,
    /// Run a local-only mock web fixture helper.
    Web {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Show configured API provider and detect supported provider CLIs locally.
    Providers,
    /// Show the floating Windows island.
    Island,
    /// Ask an installed provider CLI for a text reply.
    Ask {
        provider: String,
        prompt: String,
        #[arg(long)]
        model: Option<String>,
    },
    /// Show the local step log location.
    Status,
    /// Run a local file task.
    Files {
        #[command(subcommand)]
        task: FileTask,
    },
    /// Read browser tabs or page text through a local Chrome DevTools endpoint.
    Browser {
        #[command(subcommand)]
        task: BrowserTask,
    },
}

#[derive(Subcommand)]
enum BrowserTask {
    /// List open page tabs.
    Tabs,
    /// Read visible text from the selected page index.
    Snapshot {
        #[arg(default_value_t = 0)]
        index: usize,
    },
}

pub(crate) async fn run() -> Result<()> {
    match Cli::parse().command {
        Some(Command::InspectUi { depth }) => platform::inspect_foreground(depth)?,
        Some(Command::GeminiPing) => gemini::ping().await?,
        Some(Command::Plan { task }) => {
            let state = platform::capture_foreground(3)?;
            gemini::plan(&task, &state).await?;
        }
        Some(Command::Run { task }) => {
            println!(
                "A leading open-app request is handled locally. Other task steps may send task text and a bounded foreground UI tree to Gemini."
            );
            println!(
                "Only allowlisted file and browser actions are available; file changes require typing APPLY."
            );
            let state = platform::capture_foreground(3)?;
            agent::run_task(&task, &state).await?;
        }
        Some(Command::Dictate) => run_dictated_task().await?,
        Some(Command::Web { args }) => web_cli::run_web_command(&args)?,
        Some(Command::Providers) => providers::show_status()?,
        Some(Command::Island) => crate::island::run()?,
        Some(Command::Ask {
            provider,
            prompt,
            model,
        }) => {
            crate::providers::ask_cli_provider(&provider, &prompt, model.as_deref()).await?;
        }
        Some(Command::Status) => logging::show_location()?,
        Some(Command::Files { task }) => tasks::run_file_task(task)?,
        Some(Command::Browser { task }) => match task {
            BrowserTask::Tabs => browser::list_tabs().await?,
            BrowserTask::Snapshot { index } => browser::snapshot(index).await?,
        },
        None => interactive_menu().await?,
    }
    Ok(())
}

/// Keep the island attached to the interactive menu's lifetime.
struct IslandProcess(Option<std::process::Child>);

impl IslandProcess {
    fn start() -> Self {
        use std::os::windows::process::CommandExt;
        let child = std::env::current_exe().ok().and_then(|exe| {
            std::process::Command::new(exe)
                .arg("island")
                .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                .spawn()
                .ok()
        });
        Self(child)
    }

    fn is_running(&mut self) -> bool {
        self.0
            .as_mut()
            .is_some_and(|child| matches!(child.try_wait(), Ok(None)))
    }
}

impl Drop for IslandProcess {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

async fn interactive_menu() -> Result<()> {
    let mut island = IslandProcess::start();
    loop {
        println!("\n===================================");
        println!(" DYNAMO-OS");
        println!("===================================");
        println!("1. Inspect the foreground Windows UI");
        println!("2. Check Gemini connection");
        println!("3. Show log database");
        println!("4. File tasks");
        println!("5. List browser tabs");
        println!("6. Read a browser page snapshot");
        println!("7. Plan a task with Gemini (sends foreground UI tree)");
        println!("8. Run a task (open-app locally; other steps may use Gemini)");
        println!("9. Dictate a task locally with TinyASR");
        println!("10. Provider status");
        println!("11. Show floating island");
        println!("0. Exit");
        print!("Choose an option: ");
        io::stdout().flush()?;

        let Some(choice) = read_line()? else { break };
        match choice.trim() {
            "1" => {
                println!("\nReading foreground UI Automation tree (read-only)...\n");
                if let Err(error) = platform::inspect_foreground(3) {
                    eprintln!("UI inspection failed: {error:#}");
                }
                pause()?;
            }
            "2" => {
                println!("\nChecking Gemini connection...\n");
                if let Err(error) = gemini::ping().await {
                    eprintln!("Gemini check failed: {error:#}");
                }
                pause()?;
            }
            "3" => {
                logging::show_location()?;
                pause()?;
            }
            "4" => file_task_menu()?,
            "5" => {
                if let Err(error) = browser::list_tabs().await {
                    eprintln!("Browser tab listing failed: {error:#}");
                }
                pause()?;
            }
            "6" => {
                if let Err(error) = browser::snapshot(0).await {
                    eprintln!("Browser snapshot failed: {error:#}");
                }
                pause()?;
            }
            "7" => {
                if let Some(task) = ask("Task to plan: ")? {
                    let state = platform::capture_foreground(3)?;
                    if let Err(error) = gemini::plan(&task, &state).await {
                        eprintln!("Planning failed: {error:#}");
                    }
                    pause()?;
                }
            }
            "8" => {
                println!(
                    "A leading open-app request is handled locally. Other task steps may send task text and a bounded foreground UI tree to Gemini."
                );
                println!(
                    "Only allowlisted file and browser actions are available; file changes require typing APPLY."
                );
                if let Some(task) = ask("Task to run: ")? {
                    let state = platform::capture_foreground(3)?;
                    if let Err(error) = agent::run_task(&task, &state).await {
                        eprintln!("Task failed: {error:#}");
                    }
                    pause()?;
                }
            }
            "9" => {
                if let Err(error) = run_dictated_task().await {
                    eprintln!("Voice task failed: {error:#}");
                }
                pause()?;
            }
            "10" => {
                if let Err(error) = providers::show_status() {
                    eprintln!("Provider status failed: {error:#}");
                }
                pause()?;
            }
            "11" => {
                if !island.is_running() {
                    island = IslandProcess::start();
                }
                println!("Floating island is running. Press Enter to return.");
                pause()?;
            }
            "0" | "q" | "quit" => break,
            _ => println!("Choose an option from 0 to 11."),
        }
    }
    Ok(())
}

async fn run_dictated_task() -> Result<()> {
    let task = crate::speech::record_transcript()?;
    println!("\nVoice transcript: {task}");
    println!(
        "Audio was transcribed locally; task text may be sent to Gemini if it needs further actions."
    );
    let state = platform::capture_foreground(3)?;
    agent::run_task(&task, &state).await
}

fn file_task_menu() -> Result<()> {
    loop {
        println!("\nFile tasks (read-only tasks run directly; changes require APPLY):");
        println!("1. List largest files");
        println!("2. Find text");
        println!("3. Rename files with a prefix");
        println!("4. Sort files by type");
        println!("5. Zip a folder");
        println!("0. Back");
        print!("Choose an option: ");
        io::stdout().flush()?;
        let Some(choice) = read_line()? else { break };
        if choice.trim() == "0" {
            break;
        }
        let task = match choice.trim() {
            "1" => {
                let Some(path) = ask("Folder path: ")? else {
                    continue;
                };
                let count = ask("How many results (1-100, default 10): ")?
                    .and_then(|value| value.parse::<usize>().ok())
                    .unwrap_or(10);
                Some(FileTask::Largest {
                    path: PathBuf::from(path),
                    count,
                })
            }
            "2" => {
                let Some(path) = ask("File or folder path: ")? else {
                    continue;
                };
                let Some(query) = ask("Text to find: ")? else {
                    continue;
                };
                Some(FileTask::FindText {
                    path: PathBuf::from(path),
                    query,
                })
            }
            "3" => {
                let Some(path) = ask("Folder path: ")? else {
                    continue;
                };
                let Some(prefix) = ask("Prefix to add to each filename: ")? else {
                    continue;
                };
                Some(FileTask::RenamePrefix {
                    path: PathBuf::from(path),
                    prefix,
                })
            }
            "4" => {
                let Some(path) = ask("Folder path: ")? else {
                    continue;
                };
                Some(FileTask::SortByType {
                    path: PathBuf::from(path),
                })
            }
            "5" => {
                let Some(source) = ask("Source folder: ")? else {
                    continue;
                };
                let Some(destination) = ask("Destination .zip path: ")? else {
                    continue;
                };
                Some(FileTask::Zip {
                    source: PathBuf::from(source),
                    destination: PathBuf::from(destination),
                })
            }
            _ => {
                println!("Choose 1, 2, 3, 4, 5, or 0.");
                None
            }
        };
        if let Some(task) = task {
            if let Err(error) = tasks::run_file_task(task) {
                eprintln!("File task failed: {error:#}");
            }
            pause()?;
        }
    }
    Ok(())
}

fn ask(prompt: &str) -> Result<Option<String>> {
    print!("{prompt}");
    io::stdout().flush()?;
    Ok(read_line()?
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty()))
}

fn read_line() -> Result<Option<String>> {
    let mut line = String::new();
    if io::stdin().read_line(&mut line)? == 0 {
        Ok(None)
    } else {
        Ok(Some(line))
    }
}

fn pause() -> Result<()> {
    println!("\nPress Enter to return.");
    let _ = read_line()?;
    Ok(())
}
