use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};

use super::publish_status;

struct Coordination {
    active: bool,
    generation: u64,
    voice_status: &'static str,
}

fn update_coordination(shared: &Mutex<Coordination>, update: impl FnOnce(&mut Coordination)) {
    let mut state = shared.lock().unwrap_or_else(|error| error.into_inner());
    update(&mut state);
}

fn wait_until_stopped(stopping: &AtomicBool, duration: Duration) -> bool {
    let start = Instant::now();
    while !stopping.load(Ordering::Acquire) && start.elapsed() < duration {
        thread::sleep(Duration::from_millis(100).min(duration.saturating_sub(start.elapsed())));
    }
    stopping.load(Ordering::Acquire)
}

/// Run the floating island and its local voice listener until the window closes.
pub(crate) fn run() -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("start task runtime")?;
    let stopping = Arc::new(AtomicBool::new(false));
    let coordination = Arc::new(Mutex::new(Coordination {
        active: false,
        generation: 0,
        voice_status: "Starting microphone",
    }));
    let (sender, receiver) = mpsc::channel::<(u64, String)>();

    let worker_stopping = Arc::clone(&stopping);
    let worker_coordination = Arc::clone(&coordination);
    let worker = thread::Builder::new()
        .name("dynamo-voice-tasks".into())
        .spawn(move || {
            while !worker_stopping.load(Ordering::Acquire) {
                let (generation, task) = match receiver.recv_timeout(Duration::from_millis(100)) {
                    Ok(command) => command,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                if task.trim().is_empty() || worker_stopping.load(Ordering::Acquire) {
                    continue;
                }
                let mut accepted = false;
                update_coordination(&worker_coordination, |state| {
                    if state.generation == generation {
                        state.active = true;
                        state.voice_status = "Idle";
                        publish_status("Thinking");
                        accepted = true;
                    }
                });
                if !accepted {
                    continue;
                }

                // Defer foreground UI capture until run_task actually needs the model,
                // keeping local deterministic commands (open app, YouTube search) instant.
                let result = runtime.block_on(async {
                    let task_future = crate::agent::run_task(&task, "");
                    tokio::pin!(task_future);
                    loop {
                        tokio::select! {
                            result = &mut task_future => break result,
                            () = tokio::time::sleep(Duration::from_millis(100)) => {
                                if worker_stopping.load(Ordering::Acquire) {
                                    break Ok(());
                                }
                            }
                        }
                    }
                });

                // Ignore commands captured while a task was in progress.
                while receiver.try_recv().is_ok() {}
                if let Err(error) = &result {
                    let message =
                        format!("Voice task failed: {error:#}").replace(&task, "[redacted]");
                    crate::speech::log_voice_error(&anyhow::anyhow!(message));
                }
                update_coordination(&worker_coordination, |state| {
                    state.active = false;
                    if !worker_stopping.load(Ordering::Acquire) {
                        match &result {
                            Ok(()) => publish_status(state.voice_status),
                            Err(error)
                                if error
                                    .to_string()
                                    .contains("This action requires approval in the console") =>
                            {
                                publish_status("Console approval required")
                            }
                            Err(_) => publish_status("Task failed"),
                        }
                    }
                });
            }
        })
        .context("start voice task worker")?;

    publish_status("Starting microphone");
    let listener_stopping = Arc::clone(&stopping);
    let listener_coordination = Arc::clone(&coordination);
    let listener = match thread::Builder::new()
        .name("dynamo-voice-listener".into())
        .spawn(move || {
            let mut backoff = Duration::from_secs(1);
            while !listener_stopping.load(Ordering::Acquire) {
                // Wait for any task already in progress before starting a new stream.
                let mut generation = None;
                while !listener_stopping.load(Ordering::Acquire) && generation.is_none() {
                    update_coordination(&listener_coordination, |state| {
                        if !state.active {
                            state.generation = state.generation.wrapping_add(1);
                            state.voice_status = "Starting microphone";
                            publish_status(state.voice_status);
                            generation = Some(state.generation);
                        }
                    });
                    if generation.is_none() {
                        wait_until_stopped(&listener_stopping, Duration::from_millis(100));
                    }
                }
                let Some(generation) = generation else { break };
                if listener_stopping.load(Ordering::Acquire) {
                    break;
                }

                // Tag commands with the stream generation so stale commands cannot start a task
                // while a replacement stream is starting.
                let (stream_sender, stream_receiver) = mpsc::channel::<String>();
                let task_sender = sender.clone();
                let forwarder = thread::Builder::new()
                    .name("dynamo-voice-commands".into())
                    .spawn(move || {
                        for command in stream_receiver {
                            if task_sender.send((generation, command)).is_err() {
                                break;
                            }
                        }
                    });
                let started = Instant::now();
                let result = match forwarder {
                    Ok(forwarder) => {
                        let result = crate::speech::listen_for_commands(
                            stream_sender,
                            Arc::clone(&listener_stopping),
                        );
                        let _ = forwarder.join();
                        result
                    }
                    Err(error) => {
                        drop(stream_sender);
                        Err(error).context("start voice command forwarding")
                    }
                };
                if listener_stopping.load(Ordering::Acquire) {
                    break;
                }
                match result {
                    Err(error) => crate::speech::log_voice_error(&error),
                    Ok(()) => crate::speech::log_voice_error(&anyhow::anyhow!(
                        "Voice listener stopped unexpectedly"
                    )),
                }
                update_coordination(&listener_coordination, |state| {
                    state.generation = state.generation.wrapping_add(1);
                    state.voice_status = "Voice unavailable";
                    if !state.active {
                        publish_status(state.voice_status);
                    }
                });
                if started.elapsed() >= Duration::from_secs(60) {
                    backoff = Duration::from_secs(1);
                }
                if wait_until_stopped(&listener_stopping, backoff) {
                    break;
                }
                backoff = (backoff * 2).min(Duration::from_secs(60));
            }
        }) {
        Ok(listener) => listener,
        Err(error) => {
            stopping.store(true, Ordering::Release);
            let _ = worker.join();
            return Err(error).context("start voice listener");
        }
    };

    let result = super::window::run();
    stopping.store(true, Ordering::Release);
    // Model loading may be in progress. Do not hold the UI shutdown on a blocking download.
    if listener.is_finished() {
        let _ = listener.join();
    }
    if worker.is_finished() {
        let _ = worker.join();
    }
    publish_status("Idle");
    result
}
