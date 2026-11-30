//! Gecko's voice: offline text-to-speech on a thread of its own.
//!
//! The model is loaded when the app starts (downloading the built-in Supertonic 3 voice
//! on first run), unloaded after a few quiet minutes to give memory back, and loaded
//! again in under a second when there is something to say.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use sherpa_onnx::{
    GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsKittenModelConfig,
    OfflineTtsKokoroModelConfig, OfflineTtsMatchaModelConfig, OfflineTtsModelConfig,
    OfflineTtsSupertonicModelConfig, OfflineTtsVitsModelConfig,
};

use crate::config::{ModelConfig, VoiceConfig, model_dir};

const SUPERTONIC_NAME: &str = "Supertonic 3";
const SUPERTONIC_URL: &str = "https://huggingface.co/csukuangfj2/sherpa-onnx-supertonic-3-tts-int8-2026-05-11/resolve/cca5a0e6c96e1d2c720986bf7e75fcc81dee3ae4/";
/// File name, size in bytes, SHA-256. Order matches the sherpa-onnx config fields.
const SUPERTONIC_FILES: [(&str, u64, &str); 7] = [
    (
        "duration_predictor.int8.onnx",
        3700147,
        "c3eb91414d5ff8a7a239b7fe9e34e7e2bf8a8140d8375ffb14718b1c639325db",
    ),
    (
        "text_encoder.int8.onnx",
        36416150,
        "c7befd5ea8c3119769e8a6c1486c4edc6a3bc8365c67621c881bbb774b9902ff",
    ),
    (
        "vector_estimator.int8.onnx",
        78400833,
        "20cd86fa5c6effedfda0e7cffe5b0569ca401c440a0c3a1d72bf39286c0db3fd",
    ),
    (
        "vocoder.int8.onnx",
        25991073,
        "e923d60f53f95eb1ce235f1dc33ec56d9c057823c96fa6f8acf98f32b0da6152",
    ),
    (
        "tts.json",
        8253,
        "42078d3aef1cd43ab43021f3c54f47d2d75ceb4e75f627f118890128b06a0d09",
    ),
    (
        "unicode_indexer.bin",
        262144,
        "8402ca48e5189a8950138580b0fff64db6f072f24ac07cd54ba8b2fbb9883b30",
    ),
    (
        "voice.bin",
        517168,
        "67d5209b0ee8ce6c74105ffbe12fe6a7628aea3b4ba2fcb308a4a67938a93ce8",
    ),
];
/// Languages Supertonic 3 accepts (as reported by sherpa-onnx 2.0.3).
const SUPERTONIC_LANGS: [&str; 31] = [
    "en", "ko", "ja", "ar", "bg", "cs", "da", "de", "el", "es", "et", "fi", "fr", "hi", "hr", "hu",
    "id", "it", "lt", "lv", "nl", "pl", "pt", "ro", "ru", "sk", "sl", "sv", "tr", "uk", "vi",
];

/// What the voice is doing, for the menu. The UI turns it into words in the current locale.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Preparing,
    Downloading(u32),
    Loading,
    Ready(String),
    Sleeping(String),
    Unsupported(String),
    Failed(String),
}

enum Command {
    Say(String, u64),
    Stop,
    Configure(Box<VoiceConfig>, String),
    Quit,
}

/// Loudness envelope of the line being played, for lip-sync.
struct Speech {
    start: Instant,
    until: Instant,
    levels: Vec<f32>,
}

/// Seconds of audio per loudness value.
const LEVEL_STEP: f64 = 0.02;

struct Shared {
    status: Mutex<Status>,
    speech: Mutex<Option<Speech>>,
    /// Lines asked for and not yet finished (spoken, cut off, or failed).
    pending: AtomicUsize,
    /// Bumped by `stop`; lines from an older generation are dropped.
    generation: AtomicU64,
}

pub struct Voice {
    commands: Sender<Command>,
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Voice {
    pub fn spawn(config: VoiceConfig, language: String) -> Self {
        let shared = Arc::new(Shared {
            status: Mutex::new(Status::Preparing),
            speech: Mutex::new(None),
            pending: AtomicUsize::new(0),
            generation: AtomicU64::new(0),
        });
        let (commands, receiver) = channel();
        let worker = Worker {
            shared: shared.clone(),
            config,
            language,
            engine: None,
            playing: None,
        };
        let thread = std::thread::Builder::new()
            .name("voice".into())
            .spawn(move || worker.run(receiver))
            .expect("could not start the voice thread");
        Self {
            commands,
            shared,
            thread: Some(thread),
        }
    }

    pub fn say(&self, text: String) {
        self.shared.pending.fetch_add(1, Ordering::SeqCst);
        let generation = self.shared.generation.load(Ordering::SeqCst);
        let _ = self.commands.send(Command::Say(text, generation));
    }

    /// Cut the current line and drop any that are queued.
    pub fn stop(&self) {
        self.shared.generation.fetch_add(1, Ordering::SeqCst);
        *self.shared.speech.lock().unwrap() = None;
        let _ = self.commands.send(Command::Stop);
    }

    pub fn configure(&self, config: VoiceConfig, language: String) {
        let _ = self
            .commands
            .send(Command::Configure(Box::new(config), language));
    }

    /// Nothing queued, being synthesised or playing.
    pub fn is_idle(&self) -> bool {
        self.shared.pending.load(Ordering::SeqCst) == 0
    }

    /// How loud the line being played is right now, 0..1; `None` when not talking.
    pub fn loudness(&self) -> Option<f32> {
        let speech = self.shared.speech.lock().unwrap();
        let speech = speech.as_ref()?;
        let now = Instant::now();
        if now >= speech.until {
            return None;
        }
        let index =
            (now.saturating_duration_since(speech.start).as_secs_f64() / LEVEL_STEP) as usize;
        Some(speech.levels.get(index).copied().unwrap_or(0.0))
    }

    pub fn status(&self) -> Status {
        self.shared.status.lock().unwrap().clone()
    }

    /// Block until everything asked for has been said (for `--demo`).
    pub fn wait(&self) {
        while !self.is_idle() {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Engine {
    tts: OfflineTts,
    name: String,
    generation: GenerationConfig,
}

struct Playing {
    _sink: rodio::MixerDeviceSink,
    _player: rodio::Player,
    until: Instant,
}

struct Worker {
    shared: Arc<Shared>,
    config: VoiceConfig,
    language: String,
    engine: Option<Engine>,
    playing: Option<Playing>,
}

impl Worker {
    fn run(mut self, commands: Receiver<Command>) {
        let mut last_used = Instant::now();
        self.warm_up();
        loop {
            match commands.recv_timeout(Duration::from_millis(100)) {
                Ok(Command::Say(text, generation)) => {
                    if generation == self.shared.generation.load(Ordering::SeqCst)
                        && self.speak(&text, generation)
                    {
                        last_used = Instant::now();
                    } else {
                        self.finish_one();
                    }
                }
                Ok(Command::Stop) => {
                    if self.playing.take().is_some() {
                        self.finish_one();
                    }
                }
                Ok(Command::Configure(config, language)) => {
                    if *config != self.config || language != self.language {
                        self.config = *config;
                        self.language = language;
                        self.engine = None;
                        trim_memory();
                        self.warm_up();
                        last_used = Instant::now();
                    }
                }
                Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if self
                .playing
                .as_ref()
                .is_some_and(|p| Instant::now() >= p.until)
            {
                self.playing = None;
                self.finish_one();
            }
            if self.playing.is_none()
                && last_used.elapsed()
                    > Duration::from_secs(self.config.unload_after_seconds.max(10))
                && let Some(engine) = self.engine.take()
            {
                self.set_status(Status::Sleeping(engine.name));
                drop(engine.tts);
                trim_memory();
            }
        }
    }

    fn finish_one(&self) {
        let _ = self
            .shared
            .pending
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
    }

    fn set_status(&self, status: Status) {
        *self.shared.status.lock().unwrap() = status;
    }

    fn warm_up(&mut self) {
        if self.engine.is_none() {
            match build_engine(&self.config, &self.language, &|status| {
                self.set_status(status)
            }) {
                Ok(engine) => {
                    self.set_status(Status::Ready(engine.name.clone()));
                    self.engine = Some(engine);
                }
                Err(status) => self.set_status(status),
            }
        }
    }

    /// Returns `true` when the line is now playing.
    fn speak(&mut self, text: &str, generation: u64) -> bool {
        self.warm_up();
        let Some(engine) = &self.engine else {
            return false;
        };
        let Some(audio) = engine.tts.generate_with_config(
            text,
            &engine.generation,
            None::<fn(&[f32], f32) -> bool>,
        ) else {
            return false;
        };
        let (samples, rate) = (audio.samples().to_vec(), audio.sample_rate());
        if samples.is_empty() || rate <= 0 {
            self.set_status(Status::Failed("no audio".into()));
            return false;
        }
        if generation != self.shared.generation.load(Ordering::SeqCst) {
            return false;
        }
        let seconds = samples.len() as f64 / rate as f64;
        if self.playing.take().is_some() {
            self.finish_one();
        }
        let mut sink = match rodio::DeviceSinkBuilder::open_default_sink() {
            Ok(sink) => sink,
            Err(error) => {
                self.set_status(Status::Failed(format!("audio output: {error}")));
                return false;
            }
        };
        sink.log_on_drop(false);
        let levels = loudness_envelope(&samples, rate as f64);
        let player = rodio::Player::connect_new(sink.mixer());
        player.append(rodio::buffer::SamplesBuffer::new(
            NonZero::new(1).unwrap(),
            NonZero::new(rate as u32).unwrap(),
            samples,
        ));
        let start = Instant::now();
        let until = start + Duration::from_secs_f64(seconds + 0.15);
        *self.shared.speech.lock().unwrap() = Some(Speech {
            start,
            until,
            levels,
        });
        self.playing = Some(Playing {
            _sink: sink,
            _player: player,
            until,
        });
        let name = self
            .engine
            .as_ref()
            .map(|e| e.name.clone())
            .unwrap_or_default();
        self.set_status(Status::Ready(name));
        true
    }
}

/// Loudness per `LEVEL_STEP` of audio, 0..1, scaled so the loud parts of this line reach 1.
fn loudness_envelope(samples: &[f32], rate: f64) -> Vec<f32> {
    let window = ((rate * LEVEL_STEP) as usize).max(1);
    let rms: Vec<f32> = samples
        .chunks(window)
        .map(|chunk| (chunk.iter().map(|s| s * s).sum::<f32>() / chunk.len() as f32).sqrt())
        .collect();
    let mut sorted = rms.clone();
    sorted.sort_by(f32::total_cmp);
    let loud = sorted
        .get(sorted.len() * 9 / 10)
        .copied()
        .unwrap_or(0.0)
        .max(1e-4);
    rms.iter().map(|r| (r / loud).min(1.0)).collect()
}

fn build_engine(
    config: &VoiceConfig,
    language: &str,
    status: &dyn Fn(Status),
) -> Result<Engine, Status> {
    let mut generation = GenerationConfig {
        sid: config.speaker,
        speed: config.speed,
        ..Default::default()
    };
    let mut model = OfflineTtsModelConfig {
        num_threads: config.threads.max(1),
        provider: Some("cpu".into()),
        ..Default::default()
    };
    let name;
    match &config.model {
        None => {
            name = SUPERTONIC_NAME.to_owned();
            if !SUPERTONIC_LANGS.contains(&language) {
                return Err(Status::Unsupported(name));
            }
            let folder = model_dir().join("supertonic-3-int8");
            download_supertonic(&folder, status).map_err(Status::Failed)?;
            model.supertonic = supertonic_files(&folder);
            set_supertonic_options(&mut generation, config, language);
        }
        Some(custom) => {
            name = custom_name(custom);
            let path = |field: &Option<String>| custom.path(field);
            match custom.kind.as_str() {
                "supertonic" => {
                    let folder = custom
                        .folder
                        .clone()
                        .ok_or_else(|| Status::Failed("supertonic needs a folder".into()))?;
                    model.supertonic = supertonic_files(&folder);
                    let lang = custom.lang.as_deref().unwrap_or(language);
                    set_supertonic_options(&mut generation, config, lang);
                }
                "vits" | "piper" => {
                    model.vits = OfflineTtsVitsModelConfig {
                        model: path(&custom.model),
                        lexicon: path(&custom.lexicon),
                        tokens: path(&custom.tokens),
                        data_dir: path(&custom.data_dir),
                        dict_dir: path(&custom.dict_dir),
                        ..Default::default()
                    }
                }
                "matcha" => {
                    model.matcha = OfflineTtsMatchaModelConfig {
                        acoustic_model: path(&custom.acoustic_model),
                        vocoder: path(&custom.vocoder),
                        lexicon: path(&custom.lexicon),
                        tokens: path(&custom.tokens),
                        data_dir: path(&custom.data_dir),
                        dict_dir: path(&custom.dict_dir),
                        ..Default::default()
                    }
                }
                "kokoro" => {
                    model.kokoro = OfflineTtsKokoroModelConfig {
                        model: path(&custom.model),
                        voices: path(&custom.voices),
                        tokens: path(&custom.tokens),
                        data_dir: path(&custom.data_dir),
                        dict_dir: path(&custom.dict_dir),
                        lexicon: path(&custom.lexicon),
                        lang: custom.lang.clone(),
                        ..Default::default()
                    }
                }
                "kitten" => {
                    model.kitten = OfflineTtsKittenModelConfig {
                        model: path(&custom.model),
                        voices: path(&custom.voices),
                        tokens: path(&custom.tokens),
                        data_dir: path(&custom.data_dir),
                        lexicon: path(&custom.lexicon),
                        ..Default::default()
                    }
                }
                other => return Err(Status::Failed(format!("unknown model kind \"{other}\""))),
            }
            let fields = [
                &custom.model,
                &custom.tokens,
                &custom.data_dir,
                &custom.lexicon,
                &custom.dict_dir,
                &custom.voices,
                &custom.acoustic_model,
                &custom.vocoder,
            ];
            if let Some(missing) = fields
                .into_iter()
                .filter_map(path)
                .find(|p| !Path::new(p).exists())
            {
                return Err(Status::Failed(format!("not found: {missing}")));
            }
        }
    }
    status(Status::Loading);
    let tts = OfflineTts::create(&OfflineTtsConfig {
        model,
        ..Default::default()
    })
    .ok_or_else(|| Status::Failed(format!("{name} could not be loaded")))?;
    Ok(Engine {
        tts,
        name,
        generation,
    })
}

fn set_supertonic_options(generation: &mut GenerationConfig, config: &VoiceConfig, language: &str) {
    generation.num_steps = config.steps.max(1);
    generation.extra = Some(HashMap::from([(
        "lang".to_owned(),
        serde_json::json!(language),
    )]));
}

fn supertonic_files(folder: &Path) -> OfflineTtsSupertonicModelConfig {
    let file = |index: usize| {
        Some(
            folder
                .join(SUPERTONIC_FILES[index].0)
                .to_string_lossy()
                .into_owned(),
        )
    };
    OfflineTtsSupertonicModelConfig {
        duration_predictor: file(0),
        text_encoder: file(1),
        vector_estimator: file(2),
        vocoder: file(3),
        tts_json: file(4),
        unicode_indexer: file(5),
        voice_style: file(6),
    }
}

fn custom_name(custom: &ModelConfig) -> String {
    let source = custom
        .model
        .as_deref()
        .or(custom.acoustic_model.as_deref())
        .map(PathBuf::from)
        .or(custom.folder.clone());
    let stem = source
        .as_deref()
        .and_then(Path::file_stem)
        .map(|s| s.to_string_lossy().into_owned());
    match stem {
        Some(stem) => format!("{} · {stem}", custom.kind),
        None => custom.kind.clone(),
    }
}

/// Fetch any missing or incomplete Supertonic file, checking size and SHA-256.
fn download_supertonic(folder: &Path, status: &dyn Fn(Status)) -> Result<(), String> {
    let missing: Vec<_> = SUPERTONIC_FILES
        .iter()
        .filter(|(name, size, _)| {
            std::fs::metadata(folder.join(name)).map(|m| m.len()).ok() != Some(*size)
        })
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let total: u64 = missing.iter().map(|(_, size, _)| size).sum();
    let mut done = 0u64;
    status(Status::Downloading(0));
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_per_read(Some(Duration::from_secs(30)))
            .build(),
    );
    for (name, size, checksum) in missing {
        let url = format!("{SUPERTONIC_URL}{name}?download=true");
        let response = agent
            .get(&url)
            .call()
            .map_err(|e| format!("download: {e}"))?;
        let mut reader = response.into_body().into_reader();
        let temporary = folder.join(format!("{name}.part"));
        let mut output = std::fs::File::create(&temporary).map_err(|e| e.to_string())?;
        let mut digest = Sha256::new();
        let mut buffer = vec![0u8; 1 << 20];
        let mut written = 0u64;
        let result = loop {
            let count = match reader.read(&mut buffer) {
                Ok(0) => break Ok(()),
                Ok(count) => count,
                Err(error) => break Err(format!("download: {error}")),
            };
            written += count as u64;
            if written > *size {
                break Err(format!("{name} is larger than expected"));
            }
            digest.update(&buffer[..count]);
            if let Err(error) = output.write_all(&buffer[..count]) {
                break Err(error.to_string());
            }
            status(Status::Downloading(((done + written) * 100 / total) as u32));
        };
        drop(output);
        let verified = result.and_then(|()| {
            let actual: String = digest
                .finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            if written == *size && actual == *checksum {
                Ok(())
            } else {
                Err(format!("{name} failed its checksum"))
            }
        });
        if let Err(error) = verified.and_then(|()| {
            std::fs::rename(&temporary, folder.join(name)).map_err(|e| e.to_string())
        }) {
            let _ = std::fs::remove_file(&temporary);
            return Err(error);
        }
        done += size;
    }
    Ok(())
}

/// Hand unused pages back to Windows after the model is dropped.
fn trim_memory() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
        SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}
