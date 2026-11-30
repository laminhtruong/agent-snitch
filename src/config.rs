//! Settings live in `%APPDATA%\AgentSnitch\`:
//! - `config.toml`: written by the user (voice model, pacing). Created from a commented
//!   template on first run and never rewritten by the app.
//! - `state.json`: remembered by the app (position, switches, language, and the voice
//!   chosen in the settings window, which overrides `config.toml`'s).
//! - `locales\`: user line files, see `locale.rs`.
//! - `characters\`: user characters, see `character.rs`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("AgentSnitch")
}

/// Downloaded voice models are big, so they go to the local (non-roaming) profile.
pub fn model_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(data_dir);
    base.join("AgentSnitch")
}

fn home() -> PathBuf {
    PathBuf::from(
        std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .unwrap_or_default(),
    )
}

/// Claude Code's folders: `CLAUDE_CONFIG_DIR` or `~/.claude`, plus any `~/.claude-<name>`
/// (a second account) and the extra folders listed in the settings.
pub fn claude_dirs(extra: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs = vec![
        std::env::var_os("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join(".claude")),
    ];
    let accounts = std::fs::read_dir(home())
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(".claude-"))
                && path.join("projects").is_dir()
        });
    for dir in accounts.chain(extra.iter().map(|dir| expand_home(dir))) {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

fn expand_home(path: &Path) -> PathBuf {
    match path.strip_prefix("~") {
        Ok(rest) => home().join(rest),
        Err(_) => path.to_path_buf(),
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Minimum seconds between two progress reports.
    pub progress_seconds: u32,
    /// More Claude Code folders to watch, besides `~/.claude` and `~/.claude-*`.
    pub claude_dirs: Vec<PathBuf>,
    /// When to say the agent needs you or seems stuck.
    pub attention: Attention,
    /// The voice used for every language without its own entry in `voices`.
    pub voice: VoiceConfig,
    /// Per-language voices, keyed by locale code.
    pub voices: HashMap<String, VoiceConfig>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            progress_seconds: 60,
            claude_dirs: Vec::new(),
            attention: Attention::default(),
            voice: VoiceConfig::default(),
            voices: HashMap::new(),
        }
    }
}

/// Seconds before Gecko speaks up about a session; 0 switches that report off.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Attention {
    /// A session has been waiting for you (permission, plan, question) this long.
    pub delay_seconds: u32,
    /// Say it once more if it is still waiting after this long.
    pub remind_seconds: u32,
    /// A shell command has been running this long.
    pub long_command_seconds: u32,
    /// A working session has written nothing for this long.
    pub quiet_seconds: u32,
}

impl Default for Attention {
    fn default() -> Self {
        Self {
            delay_seconds: 6,
            remind_seconds: 120,
            long_command_seconds: 90,
            quiet_seconds: 180,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VoiceConfig {
    pub speaker: i32,
    pub speed: f32,
    /// 1.0 is the model's own voice; higher sounds smaller and more cartoonish.
    pub pitch: f32,
    /// Denoising steps (Supertonic only): more is smoother but slower.
    pub steps: i32,
    pub threads: i32,
    /// Unload the model after this many quiet seconds to give memory back.
    pub unload_after_seconds: u64,
    /// A sherpa-onnx model of your own; when absent, the built-in voice is downloaded and
    /// used: Piper vais1000 for Vietnamese, Supertonic 3 for everything else.
    pub model: Option<ModelConfig>,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            speaker: 1,
            speed: 1.25,
            pitch: 1.0,
            steps: 6,
            threads: 2,
            unload_after_seconds: 300,
            model: None,
        }
    }
}

/// Paths of a sherpa-onnx text-to-speech model. Which fields matter depends on `kind`;
/// relative paths are resolved against `folder`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModelConfig {
    /// `supertonic`, `vits` (includes Piper), `matcha`, `kokoro`, `kitten`, or `babble`
    /// (no model: cartoon gibberish in any language).
    pub kind: String,
    pub folder: Option<PathBuf>,
    pub model: Option<String>,
    pub tokens: Option<String>,
    pub data_dir: Option<String>,
    pub lexicon: Option<String>,
    pub dict_dir: Option<String>,
    pub voices: Option<String>,
    pub acoustic_model: Option<String>,
    pub vocoder: Option<String>,
    /// Language passed to multi-language models (Kokoro, Supertonic).
    pub lang: Option<String>,
}

impl ModelConfig {
    pub fn path(&self, field: &Option<String>) -> Option<String> {
        let value = field.as_deref().filter(|v| !v.is_empty())?;
        let path = Path::new(value);
        let full = match &self.folder {
            Some(folder) if path.is_relative() => folder.join(path),
            _ => path.to_path_buf(),
        };
        Some(full.to_string_lossy().into_owned())
    }
}

impl Config {
    /// Start `config.toml` over from the template, keeping the old one as `config.toml.bak`.
    pub fn reset(dir: &Path) {
        let path = dir.join("config.toml");
        let _ = std::fs::create_dir_all(dir);
        if path.exists() {
            let _ = std::fs::rename(&path, dir.join("config.toml.bak"));
        }
        let _ = std::fs::write(&path, TEMPLATE);
    }

    /// Load `config.toml`, creating it from the template the first time.
    /// A broken file falls back to defaults and returns the error for the menu.
    pub fn load(dir: &Path) -> (Self, Option<String>) {
        let path = dir.join("config.toml");
        if !path.exists() {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(&path, TEMPLATE);
        }
        match std::fs::read_to_string(&path) {
            Ok(text) => match toml::from_str(&text) {
                Ok(config) => (config, None),
                Err(error) => (
                    Self::default(),
                    Some(format!("config.toml: {}", error.message())),
                ),
            },
            Err(_) => (Self::default(), None),
        }
    }

    pub fn voice_for(&self, language: &str) -> &VoiceConfig {
        self.voices.get(language).unwrap_or(&self.voice)
    }
}

/// Work out a sherpa-onnx voice from one of its `.onnx` files and the files beside it,
/// laid out as the downloads on the sherpa-onnx model page are. Returns a name for it
/// (the folder's) and its settings.
pub fn detect_model(file: &Path) -> Result<(String, ModelConfig), String> {
    let folder = file.parent().ok_or("the file has no folder")?.to_path_buf();
    let file_name = file
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("unreadable file name")?
        .to_owned();
    let name = folder
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&file_name)
        .to_owned();
    let has = |n: &str| folder.join(n).exists();
    let optional = |n: &str| has(n).then(|| n.to_owned());
    let hint = format!("{name} {file_name}").to_lowercase();
    let mut model = ModelConfig {
        folder: Some(folder.clone()),
        ..Default::default()
    };
    if has("tts.json") && has("unicode_indexer.bin") {
        model.kind = "supertonic".into();
        return Ok((name, model));
    }
    if !has("tokens.txt") {
        return Err(format!("tokens.txt is missing beside {file_name}"));
    }
    model.tokens = Some("tokens.txt".into());
    model.data_dir = optional("espeak-ng-data");
    model.lexicon = optional("lexicon.txt");
    model.dict_dir = optional("dict");
    if hint.contains("matcha") {
        let vocoder = std::fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .find(|n| {
                let lower = n.to_lowercase();
                *n != file_name
                    && lower.ends_with(".onnx")
                    && ["vocos", "hifigan", "vocoder"]
                        .iter()
                        .any(|v| lower.contains(v))
            })
            .ok_or("Matcha needs its vocoder (vocos-*.onnx) in the same folder")?;
        model.kind = "matcha".into();
        model.acoustic_model = Some(file_name);
        model.vocoder = Some(vocoder);
    } else if has("voices.bin") {
        model.kind = if hint.contains("kitten") {
            "kitten"
        } else {
            "kokoro"
        }
        .into();
        model.model = Some(file_name);
        model.voices = Some("voices.bin".into());
    } else {
        model.kind = "vits".into();
        model.model = Some(file_name);
    }
    Ok((name, model))
}

const TEMPLATE: &str = r#"# Agent Snitch settings. Edit, then press "Reload settings and lines" in Gecko's
# settings window. The model, speaker, speed and pitch picked in that window win over
# [voice] below until you press "Reset voice" there.

# Minimum seconds between two progress reports.
progress_seconds = 60

# Other Claude Code folders to watch (~/.claude and ~/.claude-<name> are found on their own).
# claude_dirs = ['D:\work\.claude']

[attention]
# Seconds before Gecko tells you a session needs you or seems stuck; 0 turns one off.
delay_seconds = 6            # waiting for your permission, plan approval or answer
remind_seconds = 120         # still waiting: say it once more
long_command_seconds = 90    # a command is still running
quiet_seconds = 180          # working, but nothing new for this long

[voice]
# The built-in voice is Supertonic 3, downloaded once (about 139 MiB) and run offline.
# It speaks 31 languages, including English, Japanese, Korean, French, German and
# Spanish, but not Chinese or Thai. Vietnamese gets a Piper voice trained on Vietnamese
# only (about 60 MiB), which sounds far more natural.
speaker = 1      # Supertonic has 10 speakers: 0 to 9
speed = 1.25
pitch = 1.0      # 1.0 is the model's own voice; higher sounds like a little cartoon gecko
steps = 6        # Supertonic quality steps; more is smoother but slower
threads = 2
unload_after_seconds = 300   # free ~250 MB of memory after 5 quiet minutes

# No download, any language, almost no memory: cartoon gibberish instead of words.
# speaker sets the pitch (0 low to 9 high).
# [voice.model]
# kind = "babble"

# To use your own sherpa-onnx model for every language, uncomment and edit:
# [voice.model]
# kind = "vits"   # supertonic | vits (also Piper) | matcha | kokoro | kitten
# folder = 'D:\tts\vits-piper-en_US-amy-low'
# model = "en_US-amy-low.onnx"
# tokens = "tokens.txt"
# data_dir = "espeak-ng-data"

# Or give one language its own voice, keyed by locale code:
# [voices.zh]
# speaker = 0
# speed = 1.0
# [voices.zh.model]
# kind = "matcha"
# folder = 'D:\tts\matcha-icefall-zh-baker'
# acoustic_model = "model-steps-3.onnx"
# vocoder = 'D:\tts\vocos-22khz-univ.onnx'
# lexicon = "lexicon.txt"
# tokens = "tokens.txt"
# dict_dir = "dict"
#
# Models: https://k2-fsa.github.io/sherpa/onnx/tts/pretrained_models/index.html
"#;

/// What the app remembers between runs.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub position: Option<(i32, i32)>,
    pub enabled: Vec<String>,
    /// A locale code, or "auto" to follow Windows.
    pub language: String,
    /// Id of the character on screen.
    pub character: String,
    /// Report kinds the user has seen in the menu; newer kinds start out on.
    pub known: Vec<String>,
    /// Voice changes made in the settings window, on top of `config.toml`.
    pub voice: VoiceChoice,
    /// Models added from the settings window.
    pub models: Vec<SavedModel>,
}

/// Built-in voices the settings window can pick, besides the user's own models.
pub const SUPERTONIC: &str = "@supertonic";
pub const BABBLE: &str = "@babble";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceChoice {
    /// Empty: as `config.toml` says. Otherwise `SUPERTONIC`, `BABBLE`, or a saved model's name.
    pub model: String,
    pub speaker: Option<i32>,
    pub speed: Option<f32>,
    pub pitch: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedModel {
    pub name: String,
    pub model: ModelConfig,
}

impl Default for State {
    fn default() -> Self {
        Self {
            position: None,
            enabled: vec![
                "attention".into(),
                "progress".into(),
                "error".into(),
                "done".into(),
            ],
            language: "auto".into(),
            character: "gecko".into(),
            known: Vec::new(),
            voice: VoiceChoice::default(),
            models: Vec::new(),
        }
    }
}

impl State {
    /// `config.toml`'s voice with the settings window's choices on top.
    pub fn apply_voice(&self, mut voice: VoiceConfig) -> VoiceConfig {
        let choice = &self.voice;
        match choice.model.as_str() {
            "" => {}
            SUPERTONIC => {
                voice.model = Some(ModelConfig {
                    kind: "supertonic".into(),
                    ..Default::default()
                })
            }
            BABBLE => {
                voice.model = Some(ModelConfig {
                    kind: "babble".into(),
                    ..Default::default()
                })
            }
            name => {
                if let Some(saved) = self.models.iter().find(|m| m.name == name) {
                    voice.model = Some(saved.model.clone());
                }
            }
        }
        voice.speaker = choice.speaker.unwrap_or(voice.speaker);
        voice.speed = choice.speed.unwrap_or(voice.speed);
        voice.pitch = choice.pitch.unwrap_or(voice.pitch);
        voice
    }

    pub fn load(dir: &Path) -> Self {
        std::fs::read(dir.join("state.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) {
        let _ = std::fs::create_dir_all(dir);
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let temporary = dir.join("state.json.tmp");
            if std::fs::write(&temporary, json).is_ok() {
                let _ = std::fs::rename(temporary, dir.join("state.json"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_parses_to_defaults() {
        let config: Config = toml::from_str(TEMPLATE).unwrap();
        assert_eq!(config.progress_seconds, 60);
        assert_eq!(config.voice, VoiceConfig::default());
        assert_eq!(config.attention, Attention::default());
    }

    #[test]
    fn custom_models_per_language_resolve_relative_paths() {
        let config: Config = toml::from_str(
            r#"
            [voices.zh.model]
            kind = "vits"
            folder = 'D:\tts\zh'
            model = "model.onnx"
            tokens = 'E:\other\tokens.txt'
            "#,
        )
        .unwrap();
        assert!(config.voice_for("vi").model.is_none());
        let model = config.voice_for("zh").model.as_ref().unwrap();
        assert_eq!(model.path(&model.model).unwrap(), r"D:\tts\zh\model.onnx");
        assert_eq!(model.path(&model.tokens).unwrap(), r"E:\other\tokens.txt");
        assert_eq!(model.path(&model.lexicon), None);
    }

    #[test]
    fn settings_window_choices_override_config() {
        let mut state = State::default();
        assert_eq!(
            state.apply_voice(VoiceConfig::default()),
            VoiceConfig::default()
        );
        state.voice = VoiceChoice {
            model: BABBLE.into(),
            pitch: Some(1.6),
            ..Default::default()
        };
        let voice = state.apply_voice(VoiceConfig::default());
        assert_eq!(voice.model.unwrap().kind, "babble");
        assert_eq!(
            (voice.pitch, voice.speed),
            (1.6, VoiceConfig::default().speed)
        );
        // A removed model falls back to config.toml's.
        state.voice.model = "gone".into();
        assert!(state.apply_voice(VoiceConfig::default()).model.is_none());
    }

    #[test]
    fn models_are_recognised_from_their_files() {
        let root = std::env::temp_dir().join(format!("agent-snitch-models-{}", std::process::id()));
        let make = |folder: &str, files: &[&str]| {
            let dir = root.join(folder);
            std::fs::create_dir_all(&dir).unwrap();
            for file in files {
                if let Some(sub) = file.strip_suffix('/') {
                    std::fs::create_dir_all(dir.join(sub)).unwrap();
                } else {
                    std::fs::write(dir.join(file), "").unwrap();
                }
            }
            dir
        };
        let detect = |dir: &Path, file: &str| detect_model(&dir.join(file));

        let piper = make(
            "vits-piper-en_US-amy-low",
            &["en_US-amy-low.onnx", "tokens.txt", "espeak-ng-data/"],
        );
        let (name, model) = detect(&piper, "en_US-amy-low.onnx").unwrap();
        assert_eq!(
            (name.as_str(), model.kind.as_str()),
            ("vits-piper-en_US-amy-low", "vits")
        );
        assert_eq!(model.data_dir.as_deref(), Some("espeak-ng-data"));
        assert_eq!(model.lexicon, None);

        let kokoro = make(
            "kokoro-en-v0_19",
            &["model.onnx", "tokens.txt", "voices.bin"],
        );
        assert_eq!(detect(&kokoro, "model.onnx").unwrap().1.kind, "kokoro");
        let kitten = make(
            "kitten-nano-en-v0_1-fp16",
            &["model.fp16.onnx", "tokens.txt", "voices.bin"],
        );
        assert_eq!(detect(&kitten, "model.fp16.onnx").unwrap().1.kind, "kitten");

        let matcha = make(
            "matcha-icefall-en_US-ljspeech",
            &["model-steps-3.onnx", "tokens.txt", "vocos-22khz-univ.onnx"],
        );
        let model = detect(&matcha, "model-steps-3.onnx").unwrap().1;
        assert_eq!(model.vocoder.as_deref(), Some("vocos-22khz-univ.onnx"));
        let lonely = make("matcha-alone", &["model.onnx", "tokens.txt"]);
        assert!(detect(&lonely, "model.onnx").is_err());

        let supertonic = make(
            "supertonic",
            &["text_encoder.int8.onnx", "tts.json", "unicode_indexer.bin"],
        );
        let model = detect(&supertonic, "text_encoder.int8.onnx").unwrap().1;
        assert_eq!(model.kind, "supertonic");
        let bare = make("bare", &["model.onnx"]);
        assert!(detect(&bare, "model.onnx").is_err());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn typos_are_reported_not_ignored() {
        assert!(toml::from_str::<Config>("[voice]\nspeeed = 2.0\n").is_err());
    }
}
