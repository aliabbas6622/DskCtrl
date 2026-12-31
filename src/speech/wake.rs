use super::*;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

const LIVE_BUFFER_SECONDS: usize = 20;
const FOLLOWUP_WINDOW: Duration = Duration::from_secs(8);
const MAX_PREVIEW_SECONDS: usize = 4;

/// Run on a dedicated worker. Capture and transcription stay on the local device.
pub(crate) fn listen_for_commands(sender: Sender<String>, stop: Arc<AtomicBool>) -> Result<()> {
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let paths = ensure_model_files(model_dir()?)?;
    let mut models = Models::load_file(&paths.asr, &paths.vad)
        .map_err(|error| anyhow!("load local TinyASR models: {error}"))?;
    models.set_threads(
        std::thread::available_parallelism()
            .map(|n| n.get().clamp(1, 4))
            .unwrap_or(2),
    );
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .context("no default microphone input device")?;
    let supported = device
        .default_input_config()
        .context("read default microphone format")?;
    let config = supported.config();
    let channels = usize::from(config.channels).max(1);
    let rate = config.sample_rate.0;
    let capacity = (rate as usize).saturating_mul(LIVE_BUFFER_SECONDS).max(1);
    let capture = Arc::new(Mutex::new(VecDeque::<f32>::with_capacity(capacity)));
    let overflow = Arc::new(AtomicBool::new(false));
    let failed = Arc::new(AtomicBool::new(false));
    let stream_failed = Arc::clone(&failed);
    let err_fn = move |error| {
        log_voice_error(&anyhow!("microphone stream: {error}"));
        eprintln!("Microphone stream failed: {error}");
        stream_failed.store(true, Ordering::Release);
    };
    let stream = match supported.sample_format() {
        SampleFormat::F32 => build_live_stream::<f32>(
            &device,
            &config,
            channels,
            capacity,
            Arc::clone(&capture),
            Arc::clone(&overflow),
            err_fn,
        )?,
        SampleFormat::I16 => build_live_stream::<i16>(
            &device,
            &config,
            channels,
            capacity,
            Arc::clone(&capture),
            Arc::clone(&overflow),
            err_fn,
        )?,
        SampleFormat::U16 => build_live_stream::<u16>(
            &device,
            &config,
            channels,
            capacity,
            Arc::clone(&capture),
            Arc::clone(&overflow),
            err_fn,
        )?,
        format => bail!("unsupported microphone sample format {format:?}"),
    };
    stream.play().context("start microphone capture")?;
    crate::island::publish_status("Idle");
    let block_size = (rate as usize / 10).max(1);
    let mut pending = Vec::<f32>::new();
    let mut utterance = Vec::<f32>::new();
    let mut preroll = Vec::<f32>::new();
    let mut quiet_blocks = 0usize;
    let mut voiced_blocks = 0usize;
    let mut last_preview_len = 0usize;
    let mut awaiting_until: Option<Instant> = None;
    let mut listening_published = false;
    while !stop.load(Ordering::Acquire) {
        if failed.load(Ordering::Acquire) {
            bail!("microphone input stream failed");
        }
        {
            let mut buffer = capture
                .lock()
                .map_err(|_| anyhow!("microphone buffer poisoned"))?;
            // Never combine discontinuous audio into a command after an overrun.
            if overflow.swap(false, Ordering::AcqRel) {
                log_voice_error(&anyhow!("microphone buffer overflow; utterance reset"));
                buffer.clear();
                pending.clear();
                utterance.clear();
                preroll.clear();
                quiet_blocks = 0;
                voiced_blocks = 0;
                last_preview_len = 0;
                awaiting_until = None;
                crate::island::clear_transcript();
                if listening_published {
                    listening_published = false;
                    reset_listening();
                }
            } else {
                pending.extend(buffer.drain(..));
            }
        }
        let complete = pending.len() / block_size * block_size;
        for block in pending[..complete].chunks_exact(block_size) {
            if stop.load(Ordering::Acquire) {
                return Ok(());
            }
            let rms = (block.iter().map(|x| x * x).sum::<f32>() / block.len() as f32).sqrt();
            let voiced = rms > 0.008;
            if utterance.is_empty() {
                if awaiting_until.is_some_and(|deadline| Instant::now() >= deadline) {
                    awaiting_until = None;
                    crate::island::clear_transcript();
                    if listening_published {
                        listening_published = false;
                        reset_listening();
                    }
                }
                if !voiced {
                    preroll.extend_from_slice(block);
                    if preroll.len() > block_size * 2 {
                        preroll.drain(..block_size);
                    }
                    continue;
                }
                utterance.append(&mut preroll);
            }
            utterance.extend_from_slice(block);
            if voiced {
                quiet_blocks = 0;
                voiced_blocks = voiced_blocks.saturating_add(1);
            } else {
                quiet_blocks += 1;
            }
            // Fast wakeup (500ms) for "Hey Dynamo"; longer pause tolerance (1.1s) for commands.
            let silence_limit = if awaiting_until.is_some() { 11 } else { 5 };
            let should_finalize =
                quiet_blocks >= silence_limit || utterance.len() >= rate as usize * 12;

            // Emit live partial transcription beneath the island while listening for a command.
            // Keep preview bounded to the latest 4s every 700ms so transcription never stalls capture.
            if awaiting_until.is_some()
                && !should_finalize
                && voiced_blocks >= 2
                && utterance.len() >= last_preview_len + block_size * 7
            {
                last_preview_len = utterance.len();
                let preview_cap = (rate as usize).saturating_mul(MAX_PREVIEW_SECONDS);
                let start = utterance.len().saturating_sub(preview_cap);
                let preview_audio = resample_to_16khz(&utterance[start..], rate);
                if let Ok(partial) = transcribe_with_models(&preview_audio, &models) {
                    if !partial.is_empty() {
                        crate::island::publish_transcript(&partial);
                    }
                }
            }

            if should_finalize {
                let enough_speech = voiced_blocks >= 1;
                let audio = if enough_speech {
                    Some(resample_to_16khz(&utterance, rate))
                } else {
                    None
                };
                utterance.clear();
                quiet_blocks = 0;
                voiced_blocks = 0;
                last_preview_len = 0;
                crate::island::clear_transcript();
                let Some(audio) = audio else {
                    continue;
                };
                let transcript = transcribe_with_models(&audio, &models);
                match transcript {
                    Ok(text) => {
                        if let Some(command) = wake_command(&text) {
                            if command.is_empty() {
                                awaiting_until = Some(Instant::now() + FOLLOWUP_WINDOW);
                                if crate::island::read_status() == "Idle" {
                                    crate::island::publish_status("Listening");
                                    listening_published = true;
                                }
                            } else {
                                awaiting_until = None;
                                if listening_published {
                                    listening_published = false;
                                    reset_listening();
                                }
                                if sender.send(command).is_err() {
                                    return Ok(());
                                }
                            }
                        } else if awaiting_until.is_some() && !text.trim().is_empty() {
                            awaiting_until = None;
                            if listening_published {
                                listening_published = false;
                                reset_listening();
                            }
                            if sender.send(text).is_err() {
                                return Ok(());
                            }
                        }
                    }
                    Err(error) => {
                        log_voice_error(&error);
                        eprintln!("Local speech recognition: {error:#}");
                    }
                }
            }
        }
        pending.drain(..complete);
        std::thread::sleep(Duration::from_millis(15));
    }
    drop(stream);
    Ok(())
}

fn reset_listening() {
    if crate::island::read_status() == "Listening" {
        crate::island::publish_status("Idle");
    }
}

fn build_live_stream<T: cpal::SizedSample + ToMonoSample + Copy + Send + 'static>(
    device: &cpal::Device,
    config: &StreamConfig,
    channels: usize,
    capacity: usize,
    capture: Arc<Mutex<VecDeque<f32>>>,
    overflow: Arc<AtomicBool>,
    err_fn: impl FnMut(cpal::StreamError) + Send + 'static,
) -> Result<cpal::Stream> {
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                let Ok(mut audio) = capture.lock() else {
                    return;
                };
                for frame in data.chunks(channels) {
                    if audio.len() >= capacity {
                        audio.pop_front();
                        overflow.store(true, Ordering::Release);
                    }
                    let value = frame.iter().map(|sample| sample.to_mono()).sum::<f32>()
                        / frame.len().max(1) as f32;
                    audio.push_back(value);
                }
            },
            err_fn,
            None,
        )
        .context("open live microphone input stream")
}

fn transcribe_with_models(audio: &[f32], models: &Models) -> Result<String> {
    let mut session = Session::new(models, "en", Options::default())
        .map_err(|error| anyhow!("start TinyASR transcription: {error}"))?;
    let mut words = Vec::new();
    let mut events = session.push(audio);
    events.extend(session.finish());
    for event in events {
        match event {
            Event::Commit(committed) => words.extend(committed),
            Event::Replace(formatted) => words = formatted,
            Event::Partial { .. } | Event::Eou { .. } => {}
        }
    }
    let mut text = String::new();
    for word in words {
        if !text.is_empty() && !word.join {
            text.push(' ');
        }
        text.push_str(&word.text);
    }
    Ok(text.trim().to_owned())
}

fn is_wake_prefix(word: &str) -> bool {
    ["hey", "hi", "ok", "okay"]
        .iter()
        .any(|p| word.eq_ignore_ascii_case(p))
}

fn is_wake_name(word: &str) -> bool {
    [
        "dynamo", "dinamo", "dyanamo", "dinemo", "denamo", "dymo", "dynamic", "dynamos",
    ]
    .iter()
    .any(|n| word.eq_ignore_ascii_case(n))
}

/// Return the text after the first wake phrase, including an empty command.
fn wake_command(text: &str) -> Option<String> {
    let words = text
        .char_indices()
        .filter(|(_, c)| c.is_alphanumeric())
        .fold(Vec::<(usize, usize)>::new(), |mut spans, (i, c)| {
            if let Some((_, end)) = spans.last_mut() {
                if *end == i {
                    *end = i + c.len_utf8();
                    return spans;
                }
            }
            spans.push((i, i + c.len_utf8()));
            spans
        });
    for i in 0..words.len() {
        let (p_start, p_end) = words[i];
        if !is_wake_prefix(&text[p_start..p_end]) {
            continue;
        }
        if i + 1 < words.len() {
            let (n_start, n_end) = words[i + 1];
            if is_wake_name(&text[n_start..n_end]) {
                return Some(
                    text[n_end..]
                        .trim_matches(|c: char| c.is_whitespace() || c.is_ascii_punctuation())
                        .to_owned(),
                );
            }
        }
        if i + 2 < words.len() {
            let (a_start, a_end) = words[i + 1];
            let (b_start, b_end) = words[i + 2];
            let joined = format!("{}{}", &text[a_start..a_end], &text[b_start..b_end]);
            if is_wake_name(&joined) {
                return Some(
                    text[b_end..]
                        .trim_matches(|c: char| c.is_whitespace() || c.is_ascii_punctuation())
                        .to_owned(),
                );
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::wake_command;

    #[test]
    fn parses_wake_phrase() {
        assert_eq!(
            wake_command("Hey, Dynamo! Open notes."),
            Some("Open notes".into())
        );
        assert_eq!(wake_command("hey dynamo."), Some(String::new()));
        assert_eq!(
            wake_command("Hey, Dinamo, open Brave!"),
            Some("open Brave".into())
        );
        assert_eq!(
            wake_command("Hi dynamic open YouTube"),
            Some("open YouTube".into())
        );
        assert_eq!(
            wake_command("hey dyna mo open paint"),
            Some("open paint".into())
        );
        assert_eq!(
            wake_command("hey hey Dynamo open notes"),
            Some("open notes".into())
        );
        assert_eq!(wake_command("Dynamo is running"), None);
        assert_eq!(wake_command("hey dynamometer"), None);
    }
}
