//! Gecko's voice, on a thread of its own.
//!
//! The default is babble: no model at all, each syllable becomes a short pitched blip,
//! cartoon style, in any language. Users who want real words can plug in a sherpa-onnx
//! text-to-speech model; it is loaded when the app starts, unloaded after a few quiet
//! minutes to give memory back, and loaded again in under a second when needed.

use std::collections::HashMap;
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sherpa_onnx::{
    GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsKittenModelConfig,
    OfflineTtsKokoroModelConfig, OfflineTtsMatchaModelConfig, OfflineTtsModelConfig,
    OfflineTtsSupertonicModelConfig, OfflineTtsVitsModelConfig,
};

use crate::config::{ModelConfig, VoiceConfig};

/// Files of a Supertonic model folder, in the order of the sherpa-onnx config fields.
const SUPERTONIC_FILES: [&str; 7] = [
    "duration_predictor.int8.onnx",
    "text_encoder.int8.onnx",
    "vector_estimator.int8.onnx",
    "vocoder.int8.onnx",
    "tts.json",
    "unicode_indexer.bin",
    "voice.bin",
];

/// What the voice is doing, for the menu. The UI turns it into words in the current locale.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Preparing,
    Loading,
    Ready(String),
    Sleeping(String),
    Failed(String),
}

enum Command {
    /// Text, generation, and whether to ring a chime first.
    Say(String, u64, bool),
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
        self.send_line(text, false);
    }

    /// Ring a two-note chime, then say the line: for when the user is needed.
    pub fn call(&self, text: String) {
        self.send_line(text, true);
    }

    fn send_line(&self, text: String, chime: bool) {
        self.shared.pending.fetch_add(1, Ordering::SeqCst);
        let generation = self.shared.generation.load(Ordering::SeqCst);
        let _ = self.commands.send(Command::Say(text, generation, chime));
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
    synth: Synth,
    name: String,
}

enum Synth {
    Model {
        tts: OfflineTts,
        generation: GenerationConfig,
    },
    Babble {
        speaker: i32,
        speed: f32,
    },
}

impl Engine {
    /// Samples and their rate, or `None` when synthesis failed.
    fn synthesize(&self, text: &str) -> Option<(Vec<f32>, u32)> {
        match &self.synth {
            Synth::Model { tts, generation } => {
                let audio =
                    tts.generate_with_config(text, generation, None::<fn(&[f32], f32) -> bool>)?;
                let rate = u32::try_from(audio.sample_rate()).ok()?;
                Some((audio.samples().to_vec(), rate))
            }
            Synth::Babble { speaker, speed } => {
                Some((babble(text, *speaker, *speed, BABBLE_RATE), BABBLE_RATE))
            }
        }
    }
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
                Ok(Command::Say(text, generation, chime)) => {
                    if generation == self.shared.generation.load(Ordering::SeqCst)
                        && self.speak(&text, generation, chime)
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
            let has_model = self
                .engine
                .as_ref()
                .is_some_and(|e| matches!(e.synth, Synth::Model { .. }));
            if has_model
                && self.playing.is_none()
                && last_used.elapsed()
                    > Duration::from_secs(self.config.unload_after_seconds.max(10))
                && let Some(engine) = self.engine.take()
            {
                self.set_status(Status::Sleeping(engine.name));
                drop(engine.synth);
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

    /// Returns `true` when the line is now playing. With `chime`, the chime rings even
    /// when the voice cannot speak.
    fn speak(&mut self, text: &str, generation: u64, chime: bool) -> bool {
        self.warm_up();
        let spoken = self.engine.as_ref().and_then(|e| e.synthesize(text));
        let (mut samples, rate) = match spoken {
            Some((samples, rate)) if !samples.is_empty() && rate > 0 => (samples, rate),
            Some(_) => {
                self.set_status(Status::Failed("no audio".into()));
                (Vec::new(), BABBLE_RATE)
            }
            None => (Vec::new(), BABBLE_RATE),
        };
        let mut levels = loudness_envelope(&samples, rate as f64);
        if chime {
            // Pad the bell to whole envelope steps so the mouth stays shut while it rings.
            let step = (rate as f64 * LEVEL_STEP) as usize;
            let mut bell = chime_samples(rate);
            let steps = bell.len().div_ceil(step.max(1));
            bell.resize(steps * step, 0.0);
            levels.splice(0..0, std::iter::repeat_n(0.0, steps));
            samples.splice(0..0, bell);
        }
        if samples.is_empty() {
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
        let player = rodio::Player::connect_new(sink.mixer());
        player.append(rodio::buffer::SamplesBuffer::new(
            NonZero::new(1).unwrap(),
            NonZero::new(rate).unwrap(),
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

const BABBLE_RATE: u32 = 24000;

/// A rising two-note bell, then a short pause.
fn chime_samples(rate: u32) -> Vec<f32> {
    let rate = rate as f32;
    let mut out = Vec::new();
    for (frequency, length) in [(1318.5_f32, 0.16_f32), (1760.0, 0.32)] {
        let count = (length * rate) as usize;
        out.extend((0..count).map(|i| {
            let t = i as f32 / rate;
            let attack = (t / 0.004).min(1.0);
            let ring = (-t * 9.0).exp();
            let tone = (std::f32::consts::TAU * frequency * t).sin()
                + 0.3 * (std::f32::consts::TAU * frequency * 2.0 * t).sin();
            0.22 * attack * ring * tone
        }));
    }
    out.extend(std::iter::repeat_n(0.0, (0.18 * rate) as usize));
    out
}

/// Syllables of a line: each CJK character is one, other words get one per vowel group
/// (at least one per word). Each comes with a seed for its pitch and the pause after it.
fn syllables(text: &str) -> Vec<(u64, f32)> {
    let mut out: Vec<(u64, f32)> = Vec::new();
    for word in text.split_whitespace() {
        let before = out.len();
        let mut seed = 0u64;
        let mut in_vowel = false;
        for c in word.chars() {
            if !c.is_alphanumeric() {
                continue;
            }
            if c >= '\u{2E80}' {
                out.push((c as u64, 0.03));
                continue;
            }
            seed = seed.wrapping_mul(31).wrapping_add(c as u64);
            let vowel = is_vowel(c);
            if vowel && !in_vowel {
                out.push((seed, 0.03));
            }
            in_vowel = vowel;
        }
        if out.len() == before && seed != 0 {
            out.push((seed, 0.03));
        }
        let pause = match word.chars().last() {
            Some('.' | '!' | '?' | '\u{3002}' | '\u{FF01}' | '\u{FF1F}') => 0.32,
            Some(',' | ';' | ':' | '\u{FF0C}' | '\u{3001}') => 0.18,
            _ => 0.07,
        };
        if out.len() > before
            && let Some(last) = out.last_mut()
        {
            last.1 = pause;
        }
    }
    out
}

fn is_vowel(c: char) -> bool {
    let c = c.to_lowercase().next().unwrap_or(c);
    "aeiouy\u{e0}\u{e1}\u{e2}\u{e3}\u{e4}\u{e5}\u{e6}\u{e8}\u{e9}\u{ea}\u{eb}\u{ec}\u{ed}\u{ee}\u{ef}\u{f2}\u{f3}\u{f4}\u{f5}\u{f6}\u{f8}\u{f9}\u{fa}\u{fb}\u{fc}\u{fd}\u{103}\u{129}\u{169}\u{1a1}\u{1b0}\u{153}"
        .contains(c)
        || ('\u{1ea0}'..='\u{1ef9}').contains(&c) // Vietnamese vowels with tone marks
}

/// Cartoon gibberish: one pitched blip per syllable. `speaker` 0..9 sets the pitch.
fn babble(text: &str, speaker: i32, speed: f32, rate: u32) -> Vec<f32> {
    let rate_f = rate as f32;
    let speed = speed.clamp(0.5, 2.0);
    let base = 210.0 * 1.09_f32.powi(speaker.clamp(0, 9));
    let mut out = Vec::new();
    let mut phase = 0.0_f32;
    for (seed, pause) in syllables(text) {
        // Same syllable, same note; a little wobble so it sounds alive.
        let step = (seed % 9) as f32 - 3.0;
        let pitch = base * 2.0_f32.powf(step / 12.0) * (0.97 + fastrand::f32() * 0.06);
        let length = (0.075 + fastrand::f32() * 0.035) / speed;
        let count = (length * rate_f) as usize;
        for i in 0..count {
            let t = i as f32 / rate_f;
            let progress = t / length;
            let frequency = pitch * (1.06 - 0.1 * progress);
            phase = (phase + std::f32::consts::TAU * frequency / rate_f) % std::f32::consts::TAU;
            let envelope = (t / 0.006).min(1.0) * (1.0 - progress).powf(0.6);
            let tone = phase.sin() + 0.45 * (2.0 * phase).sin() + 0.2 * (3.0 * phase).sin();
            out.push(0.28 * envelope * tone);
        }
        out.extend(std::iter::repeat_n(0.0, (pause / speed * rate_f) as usize));
    }
    out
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
    let custom = match &config.model {
        Some(custom) if custom.kind != "babble" => custom,
        _ => {
            return Ok(Engine {
                synth: Synth::Babble {
                    speaker: config.speaker,
                    speed: config.speed,
                },
                name: "Babble".into(),
            });
        }
    };
    let name = custom_name(custom);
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
    status(Status::Loading);
    let tts = OfflineTts::create(&OfflineTtsConfig {
        model,
        ..Default::default()
    })
    .ok_or_else(|| Status::Failed(format!("{name} could not be loaded")))?;
    Ok(Engine {
        synth: Synth::Model { tts, generation },
        name,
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
                .join(SUPERTONIC_FILES[index])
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

/// Hand unused pages back to Windows after the model is dropped.
fn trim_memory() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
        SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn babble_counts_syllables_in_any_script() {
        assert_eq!(syllables("hi cat").len(), 2);
        assert_eq!(syllables("hello there").len(), 4);
        assert_eq!(syllables("Tắc Kè ơi").len(), 3);
        assert_eq!(syllables("你好").len(), 2);
        assert_eq!(syllables("ls -la").len(), 2);
        let pauses: Vec<f32> = syllables("hi, boss.").iter().map(|s| s.1).collect();
        assert_eq!(pauses, [0.18, 0.32]);
        // Same syllable, same pitch seed.
        assert_eq!(syllables("la")[0].0, syllables("la la")[1].0);
    }

    #[test]
    fn babble_makes_audio_that_lip_syncs() {
        let samples = babble("Psst, boss! Claude is waiting.", 1, 1.0, BABBLE_RATE);
        let seconds = samples.len() as f32 / BABBLE_RATE as f32;
        assert!((1.0..4.0).contains(&seconds), "{seconds}");
        assert!(samples.iter().all(|s| s.abs() <= 1.0));
        let levels = loudness_envelope(&samples, BABBLE_RATE as f64);
        assert!(levels.iter().any(|&l| l > 0.9) && levels.contains(&0.0));
    }
}
