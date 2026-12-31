//! Local microphone transcription with TinyASR.
//!
//! Model files are downloaded once from the public Hugging Face repository and
//! cached under `%LOCALAPPDATA%\DYNAMO-OS\models`. Audio is never uploaded.

use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use flate2::read::GzDecoder;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tinyasr::{Event, Models, Options, Session};

mod wake;
pub(crate) use wake::listen_for_commands;

const MODEL_BASE: &str = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/";
const MODEL_FILE: &str = "en-ru-uk.tzf";
const VAD_FILE: &str = "silero_vad.onnx";
const LID_FILE: &str = "tinylid.bin";
const MAX_RECORDING_SECONDS: usize = 60;

/// Record startup errors locally when the GUI has no console attached.
/// Audio and recognized speech are never included.
pub(crate) fn log_voice_error(error: &anyhow::Error) {
    use std::io::Write;
    static LOG_LOCK: Mutex<()> = Mutex::new(());
    let Ok(_guard) = LOG_LOCK.lock() else { return };
    let Ok(directory) = model_dir() else { return };
    let Some(directory) = directory.parent() else {
        return;
    };
    if fs::create_dir_all(directory).is_err() {
        return;
    }
    let path = directory.join("voice.log");
    if fs::metadata(&path).is_ok_and(|metadata| metadata.len() >= 64 * 1024) {
        let _ = fs::remove_file(&path);
    }
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let message = format!("{error:#}")
            .chars()
            .filter(|c| !c.is_control())
            .take(2_048)
            .collect::<String>();
        let _ = writeln!(file, "{} {message}", chrono::Utc::now().to_rfc3339());
    }
}

/// Ask for a short console recording and return its local TinyASR transcript.
pub(crate) fn record_transcript() -> Result<String> {
    let paths = ensure_model_files(model_dir()?)?;
    println!("Press Enter to start recording. Speak, then press Enter to stop.");
    wait_for_enter()?;

    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .context("Windows has no default microphone input device")?;
    let supported = device
        .default_input_config()
        .context("read default microphone format")?;
    let config = supported.config();
    let channels = usize::from(config.channels).max(1);
    let capture = Arc::new(Mutex::new(Vec::<f32>::new()));
    let callback_capture = Arc::clone(&capture);
    let err_fn = |error| eprintln!("Microphone stream warning: {error}");

    let stream = match supported.sample_format() {
        SampleFormat::F32 => {
            build_stream::<f32>(&device, &config, channels, callback_capture, err_fn)?
        }
        SampleFormat::I16 => {
            build_stream::<i16>(&device, &config, channels, callback_capture, err_fn)?
        }
        SampleFormat::U16 => {
            build_stream::<u16>(&device, &config, channels, callback_capture, err_fn)?
        }
        format => bail!(
            "microphone sample format {format:?} is not supported; choose an F32, I16, or U16 input device"
        ),
    };
    stream.play().context("start microphone capture")?;
    println!("Recording… press Enter to stop.");
    wait_for_enter()?;
    drop(stream);

    let input = capture
        .lock()
        .map_err(|_| anyhow!("microphone sample buffer was poisoned"))?
        .clone();
    if input.is_empty() {
        bail!("the microphone produced no audio");
    }
    let audio = resample_to_16khz(&input, config.sample_rate.0);
    if audio.iter().all(|sample| sample.abs() < 0.002) {
        bail!("no speech-level audio was captured; check the selected microphone");
    }

    transcribe(&audio, &paths)
}

fn wait_for_enter() -> Result<()> {
    let mut line = String::new();
    io::stdin()
        .read_line(&mut line)
        .context("read console input")?;
    Ok(())
}

trait ToMonoSample {
    fn to_mono(self) -> f32;
}

impl ToMonoSample for f32 {
    fn to_mono(self) -> f32 {
        self.clamp(-1.0, 1.0)
    }
}

impl ToMonoSample for i16 {
    fn to_mono(self) -> f32 {
        (self as f32 / i16::MAX as f32).clamp(-1.0, 1.0)
    }
}

impl ToMonoSample for u16 {
    fn to_mono(self) -> f32 {
        (self as f32 / u16::MAX as f32) * 2.0 - 1.0
    }
}

fn build_stream<T: cpal::SizedSample + ToMonoSample + Copy + Send + 'static>(
    device: &cpal::Device,
    config: &StreamConfig,
    channels: usize,
    capture: Arc<Mutex<Vec<f32>>>,
    err_fn: impl FnMut(cpal::StreamError) + Send + 'static,
) -> Result<cpal::Stream> {
    let sample_rate = config.sample_rate.0 as usize;
    let sample_cap = sample_rate.saturating_mul(MAX_RECORDING_SECONDS);
    let stream = device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                if let Ok(mut audio) = capture.lock() {
                    if audio.len() >= sample_cap {
                        return;
                    }
                    for frame in data.chunks(channels) {
                        if audio.len() >= sample_cap {
                            break;
                        }
                        let value = frame.iter().map(|sample| sample.to_mono()).sum::<f32>()
                            / frame.len().max(1) as f32;
                        audio.push(value);
                    }
                }
            },
            err_fn,
            None,
        )
        .context("open microphone input stream")?;
    Ok(stream)
}

fn resample_to_16khz(input: &[f32], input_rate: u32) -> Vec<f32> {
    const OUTPUT_RATE: u64 = 16_000;
    if input_rate == 16_000 {
        return input.to_vec();
    }
    let input_rate = u64::from(input_rate.max(1));
    let output_len = (input.len() as u64 * OUTPUT_RATE / input_rate) as usize;
    (0..output_len)
        .map(|index| {
            let source = index as f64 * input_rate as f64 / OUTPUT_RATE as f64;
            let left = source.floor() as usize;
            let fraction = (source - left as f64) as f32;
            let a = input[left.min(input.len() - 1)];
            let b = input[(left + 1).min(input.len() - 1)];
            a + (b - a) * fraction
        })
        .collect()
}

struct ModelPaths {
    asr: PathBuf,
    vad: PathBuf,
    lid: PathBuf,
}

fn model_dir() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("DYNAMO_ASR_DIR") {
        return Ok(PathBuf::from(path));
    }
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .context("LOCALAPPDATA is unavailable; set DYNAMO_ASR_DIR to a writable model cache")?;
    Ok(local.join("DYNAMO-OS").join("models"))
}

fn ensure_model_files(directory: PathBuf) -> Result<ModelPaths> {
    let directory = directory;
    fs::create_dir_all(&directory)
        .with_context(|| format!("create TinyASR model cache {}", directory.display()))?;
    let asr = ensure_asset(&directory, "en-ru-uk.tzf.gz", MODEL_FILE)?;
    let vad = ensure_asset(&directory, "silero_vad.onnx.gz", VAD_FILE)?;
    let lid = ensure_asset(&directory, "tinylid.bin.gz", LID_FILE)?;
    Ok(ModelPaths { asr, vad, lid })
}

fn ensure_asset(directory: &Path, compressed_name: &str, unpacked_name: &str) -> Result<PathBuf> {
    let compressed = directory.join(compressed_name);
    let unpacked = directory.join(unpacked_name);
    if !unpacked.is_file() {
        if !compressed.is_file() {
            let url = format!("{MODEL_BASE}{compressed_name}?download=true");
            println!("Downloading TinyASR asset {compressed_name}…");
            download_to(&url, &compressed)?;
        }
        let temporary = unpacked.with_extension("partial");
        let source = File::open(&compressed)
            .with_context(|| format!("open cached TinyASR asset {}", compressed.display()))?;
        let mut decoder = GzDecoder::new(source);
        let mut output = File::create(&temporary)
            .with_context(|| format!("create unpacked model {}", temporary.display()))?;
        io::copy(&mut decoder, &mut output).context("unpack TinyASR model file")?;
        output
            .sync_all()
            .context("flush unpacked TinyASR model file")?;
        fs::rename(&temporary, &unpacked).context("install unpacked TinyASR model file")?;
    }
    Ok(unpacked)
}

fn download_to(url: &str, destination: &Path) -> Result<()> {
    let destination = destination.to_path_buf();
    let url = url.to_owned();
    let worker = std::thread::Builder::new()
        .name("tinyasr-model-download".into())
        .spawn(move || -> Result<()> {
            let temporary = destination.with_extension("download");
            let response = reqwest::blocking::Client::builder()
                .timeout(std::time::Duration::from_secs(180))
                .build()?
                .get(url)
                .send()?
                .error_for_status()?;
            let mut response = response;
            let mut file = File::create(&temporary)?;
            io::copy(&mut response, &mut file).context("save TinyASR download")?;
            file.sync_all()?;
            fs::rename(&temporary, destination)?;
            Ok(())
        })
        .context("start TinyASR download worker")?;
    worker
        .join()
        .map_err(|_| anyhow!("TinyASR model download worker stopped unexpectedly"))??;
    Ok(())
}

fn transcribe(audio: &[f32], paths: &ModelPaths) -> Result<String> {
    let models = Models::load_file(&paths.asr, &paths.vad)
        .map_err(|error| anyhow!("load local TinyASR models: {error}"))?;
    let mut lid_bytes = Vec::new();
    File::open(&paths.lid)
        .with_context(|| format!("open language ID model {}", paths.lid.display()))?
        .read_to_end(&mut lid_bytes)?;
    let language_model = tinyasr::lid::Model::from_bytes(&lid_bytes)
        .map_err(|error| anyhow!("load TinyASR language ID model: {error}"))?;
    let language = language_model
        .detect(audio, &models.langs())
        .map(|(language, _probability)| language)
        .unwrap_or_else(|| "en".to_owned());

    let mut models = models;
    let thread_count = std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 4))
        .unwrap_or(2);
    models.set_threads(thread_count);
    let mut session = Session::new(&models, &language, Options::default())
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
    let mut transcript = String::new();
    for word in words {
        if !transcript.is_empty() && !word.join {
            transcript.push(' ');
        }
        transcript.push_str(&word.text);
    }
    if transcript.trim().is_empty() {
        bail!("TinyASR did not detect speech; try again closer to the microphone");
    }
    println!("Recognized ({language}): {transcript}");
    Ok(transcript)
}
