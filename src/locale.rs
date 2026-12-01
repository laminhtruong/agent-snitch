//! Locales: every line Gecko says and every menu label, one TOML file per language.
//!
//! Layering, later wins: built-in `en` → built-in file for the code → user file in
//! `%APPDATA%\AgentSnitch\locales\<code>.toml`. Tables merge key by key and arrays are
//! replaced whole, so a user file only needs the keys it changes, and a brand-new
//! language falls back to English for anything it leaves out.

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use toml::Table;

const BUILT_IN: [(&str, &str); 2] = [
    ("en", include_str!("../locales/en.toml")),
    ("vi", include_str!("../locales/vi.toml")),
];

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Locale {
    #[serde(skip)]
    pub code: String,
    pub meta: Meta,
    pub ui: Ui,
    pub talk: Talk,
    pub actions: HashMap<String, ActionLines>,
    pub story: Story,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Meta {
    pub name: String,
    pub voice_lang: String,
    /// Speed factor for the built-in Supertonic voice in this language.
    pub voice_speed: f32,
    pub numbers: String,
    pub dot: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Ui {
    pub mascot: String,
    pub agent: String,
    pub subagent: String,
    pub file: String,
    pub unknown_file: String,
    /// Where a session runs, used only when several are open: " in {name}".
    pub place: String,
    pub preview: String,
    pub attention: String,
    pub progress: String,
    pub error: String,
    pub detail: String,
    pub done: String,
    pub language: String,
    pub character: String,
    pub auto_language: String,
    pub open_config: String,
    pub reload: String,
    pub quit: String,
    pub settings: String,
    pub settings_title: String,
    pub general: String,
    pub speak_about: String,
    pub voice: String,
    pub voice_model: String,
    pub voice_default: String,
    pub voice_builtin: String,
    pub voice_babble: String,
    pub add_model: String,
    pub remove_model: String,
    pub pick_model: String,
    pub add_model_failed: String,
    pub speaker: String,
    pub speed: String,
    pub pitch: String,
    pub reset_voice: String,
    pub close: String,
    pub reset_all: String,
    pub reset_all_confirm: String,
    pub status_preparing: String,
    pub status_downloading: String,
    pub status_loading: String,
    pub status_ready: String,
    pub status_sleeping: String,
    pub status_unsupported: String,
    pub status_failed: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Talk {
    pub openers: Vec<String>,
    pub demo: Vec<String>,
    /// The sidekick reporting back when its subagents are done: in a good mood, after
    /// several jobs in a short while, and after too many. `{n}` is the number of jobs.
    pub sidekick_done: Vec<String>,
    pub sidekick_tired: Vec<String>,
    pub sidekick_exhausted: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ActionLines {
    pub lines: Vec<String>,
    pub quips: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Story {
    pub reads: Vec<String>,
    pub reads_then: Vec<String>,
    pub error_repeat: Vec<String>,
    pub test_fail_streak: Vec<String>,
    pub test_ok_after_fail: Vec<String>,
}

/// Every available locale, sorted by code, plus problems found in user files.
pub struct Locales {
    pub list: Vec<Locale>,
    pub warnings: Vec<String>,
}

impl Locales {
    pub fn load(user_dir: Option<&Path>) -> Self {
        let parse = |text: &str| text.parse::<Table>();
        let english = parse(BUILT_IN[0].1).expect("locales/en.toml is invalid");
        let mut layers: HashMap<String, Table> = HashMap::new();
        for (code, text) in BUILT_IN {
            let mut table = english.clone();
            merge(&mut table, parse(text).expect("built-in locale is invalid"));
            layers.insert(code.to_owned(), table);
        }

        let mut warnings = Vec::new();
        let user_files = user_dir
            .and_then(|dir| std::fs::read_dir(dir).ok())
            .into_iter()
            .flatten()
            .flatten();
        for entry in user_files {
            let path = entry.path();
            let Some(code) = locale_code(&path) else {
                continue;
            };
            let table = match std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|t| parse(&t).map_err(|e| e.to_string()))
            {
                Ok(table) => table,
                Err(error) => {
                    warnings.push(format!("{}: {error}", path.display()));
                    continue;
                }
            };
            merge(layers.entry(code).or_insert_with(|| english.clone()), table);
        }

        let mut list = Vec::new();
        for (code, table) in layers {
            match table.try_into::<Locale>() {
                Ok(mut locale) if locale.is_complete() => {
                    locale.code = code;
                    list.push(locale);
                }
                Ok(_) => warnings.push(format!("{code}: a line list is empty")),
                Err(error) => warnings.push(format!("{code}: {error}")),
            }
        }
        list.sort_by(|a, b| a.code.cmp(&b.code));
        Self { list, warnings }
    }

    /// The locale for a saved preference: a code, or "auto" to follow Windows.
    pub fn choose(&self, preference: &str) -> &Locale {
        let wanted = if preference == "auto" {
            system_language()
        } else {
            preference.to_owned()
        };
        self.list
            .iter()
            .find(|l| l.code.eq_ignore_ascii_case(&wanted))
            .or_else(|| self.list.iter().find(|l| l.code == "en"))
            .expect("built-in English locale is always present")
    }
}

impl Locale {
    /// This locale with `{me}` in every line and label replaced by the character's name,
    /// so Parrot does not introduce itself as Gecko.
    pub fn named(&self, name: &str) -> Locale {
        fn fill(value: &mut toml::Value, name: &str) {
            match value {
                toml::Value::String(s) if s.contains("{me}") => *s = s.replace("{me}", name),
                toml::Value::Array(items) => items.iter_mut().for_each(|v| fill(v, name)),
                toml::Value::Table(table) => table.iter_mut().for_each(|(_, v)| fill(v, name)),
                _ => {}
            }
        }
        let Ok(mut value) = toml::Value::try_from(self) else {
            return self.clone();
        };
        fill(&mut value, name);
        match value.try_into::<Locale>() {
            Ok(mut named) => {
                named.code = self.code.clone();
                named
            }
            Err(_) => self.clone(),
        }
    }

    fn is_complete(&self) -> bool {
        // Openers and quips may be empty (a plain, matter-of-fact locale); lines may not.
        let lists = [
            &self.talk.demo,
            &self.story.reads,
            &self.story.reads_then,
            &self.story.error_repeat,
            &self.story.test_fail_streak,
            &self.story.test_ok_after_fail,
        ];
        lists.iter().all(|list| !list.is_empty())
            && self
                .actions
                .values()
                .all(|a| !a.lines.is_empty())
    }
}

fn locale_code(path: &Path) -> Option<String> {
    if path.extension()? != "toml" {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    let valid = !stem.is_empty()
        && stem.len() <= 16
        && stem.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    valid.then(|| stem.to_ascii_lowercase())
}

/// Overlay `top` onto `base`: tables merge recursively, everything else is replaced.
fn merge(base: &mut Table, top: Table) {
    for (key, value) in top {
        match (base.get_mut(&key), value) {
            (Some(toml::Value::Table(below)), toml::Value::Table(above)) => merge(below, above),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

/// Two-letter language of the Windows user locale, e.g. "vi" for "vi-VN".
pub fn system_language() -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;
        let mut buffer = [0u16; 85];
        let length = unsafe { GetUserDefaultLocaleName(buffer.as_mut_ptr(), buffer.len() as i32) };
        if length > 1 {
            let name = String::from_utf16_lossy(&buffer[..length as usize - 1]);
            return name.split('-').next().unwrap_or("en").to_ascii_lowercase();
        }
    }
    "en".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_locales_load_completely() {
        let locales = Locales::load(None);
        assert!(locales.warnings.is_empty(), "{:?}", locales.warnings);
        let codes: Vec<&str> = locales.list.iter().map(|l| l.code.as_str()).collect();
        assert_eq!(codes, ["en", "vi"]);
        assert_eq!(locales.choose("vi").ui.quit, "Thoát");
        assert_eq!(locales.choose("xx").code, "en");
        for locale in &locales.list {
            assert_eq!(locale.actions.len(), 16, "{}", locale.code);
        }
    }

    #[test]
    fn user_files_override_and_add_languages() {
        let dir = std::env::temp_dir().join(format!("agent-snitch-locales-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("vi.toml"), "[ui]\nquit = \"Biến\"\n").unwrap();
        std::fs::write(
            dir.join("ja.toml"),
            "[meta]\nname = \"日本語\"\nvoice_lang = \"ja\"\n",
        )
        .unwrap();
        std::fs::write(dir.join("broken.toml"), "this is = = not toml").unwrap();
        let locales = Locales::load(Some(&dir));
        std::fs::remove_dir_all(&dir).ok();

        let vi = locales.choose("vi");
        assert_eq!(vi.ui.quit, "Biến");
        assert_eq!(vi.ui.preview, "Nghe thử giọng");
        let parrot = vi.named("Vẹt");
        assert!(
            parrot
                .talk
                .openers
                .iter()
                .chain(&parrot.talk.demo)
                .all(|l| !l.contains("{me}"))
        );
        assert!(parrot.talk.demo.iter().any(|l| l.contains("Vẹt")));
        assert_eq!(parrot.code, "vi");
        let ja = locales.choose("ja");
        assert_eq!(
            (ja.meta.name.as_str(), ja.meta.voice_lang.as_str()),
            ("日本語", "ja")
        );
        assert_eq!(ja.ui.quit, "Quit");
        assert_eq!(locales.warnings.len(), 1);
    }
}
