//! Settings live in `%APPDATA%\AgentSnitch\`:
//! - `config.toml`: written by the user (voice model, pacing). Created from a commented
//!   template on first run and never rewritten by the app.
//! - `state.json`: remembered by the app (position, switches, language from the menu).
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

/// Where Claude Code keeps its transcripts.
pub fn claude_projects() -> PathBuf {
    let config = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var_os("USERPROFILE")
                .or_else(|| std::env::var_os("HOME"))
                .unwrap_or_default();
            PathBuf::from(home).join(".claude")
        });
    config.join("projects")
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Minimum seconds between two progress reports.
    pub progress_seconds: u32,
    /// The voice used for every language without its own entry in `voices`.
    pub voice: VoiceConfig,
    /// Per-language voices, keyed by locale code.
    pub voices: HashMap<String, VoiceConfig>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            progress_seconds: 60,
            voice: VoiceConfig::default(),
            voices: HashMap::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VoiceConfig {
    pub speaker: i32,
    pub speed: f32,
    /// Denoising steps (Supertonic only): more is smoother but slower.
    pub steps: i32,
    pub threads: i32,
    /// Unload the model after this many quiet seconds to give memory back.
    pub unload_after_seconds: u64,
    /// A sherpa-onnx model of your own; when absent, Supertonic 3 is downloaded and used.
    pub model: Option<ModelConfig>,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            speaker: 1,
            speed: 1.08,
            steps: 6,
            threads: 2,
            unload_after_seconds: 300,
            model: None,
        }
    }
}

/// Paths of a sherpa-onnx text-to-speech model. Which fields matter depends on `kind`;
/// relative paths are resolved against `folder`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModelConfig {
    /// `supertonic`, `vits` (includes Piper), `matcha`, `kokoro` or `kitten`.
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

const TEMPLATE: &str = r#"# Agent Snitch settings. Edit, then pick "Reload settings and lines" in Gecko's menu.

# Minimum seconds between two progress reports.
progress_seconds = 60

[voice]
# The built-in voice is Supertonic 3, downloaded once (about 139 MiB) and run offline.
# It speaks 31 languages, including English, Vietnamese, Japanese, Korean, French,
# German and Spanish, but not Chinese or Thai.
speaker = 1      # Supertonic has 10 speakers: 0 to 9
speed = 1.08
steps = 6        # Supertonic quality steps; more is smoother but slower
threads = 2
unload_after_seconds = 300   # free ~250 MB of memory after 5 quiet minutes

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
}

impl Default for State {
    fn default() -> Self {
        Self {
            position: None,
            enabled: vec!["progress".into(), "error".into()],
            language: "auto".into(),
            character: "gecko".into(),
        }
    }
}

impl State {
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
    fn typos_are_reported_not_ignored() {
        assert!(toml::from_str::<Config>("[voice]\nspeeed = 2.0\n").is_err());
    }
}
