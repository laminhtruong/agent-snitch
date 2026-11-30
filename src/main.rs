//! Agent Snitch: a gecko that sits on your screen, watches your AI agents work and
//! gossips about it out loud, offline.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod animator;
mod announcer;
mod character;
mod commentary;
mod config;
mod locale;
#[cfg(windows)]
mod overlay;
mod sessions;
#[cfg(windows)]
mod settings;
mod transcript;
mod vietnamese;
mod voice;
mod watcher;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use announcer::Announcer;
use character::Entry;
use commentary::Commentator;
use config::{Config, State};
use locale::{Locale, Locales};
use sessions::Monitor;
use transcript::Category;
use voice::Voice;
use watcher::Watcher;

/// Everything the window and the background thread share.
pub struct App {
    pub data_dir: PathBuf,
    pub voice: Voice,
    pub inner: Mutex<Inner>,
    pub quit: AtomicBool,
    pub demo: AtomicBool,
    /// Re-read config.toml and the locale files.
    pub reload: AtomicBool,
    /// The language was changed from the settings window.
    pub relocale: AtomicBool,
    /// The voice was changed from the settings window.
    pub revoice: AtomicBool,
    /// The character was changed from the menu, or the characters were reloaded.
    pub recharacter: AtomicBool,
    /// Events for the character to react to, drained by the window each frame.
    pub reactions: Mutex<Vec<String>>,
}

pub struct Inner {
    pub announcer: Announcer,
    /// Kind of the line being spoken, so muting that kind can cut it short.
    pub active: Option<Category>,
    pub state: State,
    pub config: Config,
    pub locales: Locales,
    pub characters: Vec<Entry>,
    /// A problem with the user's files, shown in the menu.
    pub problem: Option<String>,
}

impl Inner {
    /// The current language, with `{me}` filled in by the chosen character's name.
    pub fn locale(&self) -> Locale {
        let locale = self.locales.choose(&self.state.language);
        locale.named(self.character().spec.display_name(&locale.code))
    }

    /// The chosen character, falling back to Gecko (and then any).
    pub fn character(&self) -> &Entry {
        let wanted = &self.state.character;
        self.characters
            .iter()
            .find(|e| e.id == *wanted)
            .or_else(|| self.characters.iter().find(|e| e.id == "gecko"))
            .or_else(|| self.characters.first())
            .expect("built-in characters are always present")
    }

    /// The voice for the current language, and the language code to give it.
    pub fn voice_settings(&self) -> (config::VoiceConfig, String) {
        let locale = self.locale();
        let voice = self.config.voice_for(&locale.code).clone();
        let mut voice = self.state.apply_voice(voice);
        if voice::uses_supertonic(&voice, &locale.meta.voice_lang) {
            voice.speed *= locale.meta.voice_speed;
        }
        (voice, locale.meta.voice_lang.clone())
    }
}

impl App {
    pub fn toggle(&self, category: Category) {
        let mut inner = self.inner.lock().unwrap();
        if inner.announcer.toggle(category) && inner.active == Some(category) {
            self.voice.stop();
        }
        let enabled = Category::ALL
            .iter()
            .filter(|c| inner.announcer.enabled.contains(c))
            .map(|c| c.key().to_owned());
        inner.state.enabled = enabled.collect();
        inner.state.save(&self.data_dir);
    }

    pub fn set_language(&self, language: String) {
        let mut inner = self.inner.lock().unwrap();
        inner.state.language = language;
        inner.state.save(&self.data_dir);
        self.relocale.store(true, Ordering::SeqCst);
    }

    /// Every setting back to default: `config.toml` from the template (the old one kept
    /// as `config.toml.bak`) and the settings window's choices. Gecko's place on screen
    /// and the models added from the settings window stay.
    pub fn reset_settings(&self) {
        let mut inner = self.inner.lock().unwrap();
        config::Config::reset(&self.data_dir);
        let old = std::mem::take(&mut inner.state);
        inner.state = State {
            position: old.position,
            models: old.models,
            known: old.known,
            ..State::default()
        };
        inner.announcer.enabled = enabled_kinds(&inner.state);
        if inner
            .active
            .is_some_and(|c| !inner.announcer.enabled.contains(&c))
        {
            self.voice.stop();
        }
        inner.state.save(&self.data_dir);
        self.reload.store(true, Ordering::SeqCst);
    }

    pub fn set_character(&self, id: String) {
        let mut inner = self.inner.lock().unwrap();
        inner.state.character = id;
        inner.state.save(&self.data_dir);
        self.recharacter.store(true, Ordering::SeqCst);
        // The lines name the character, so the commentator needs them again.
        self.relocale.store(true, Ordering::SeqCst);
    }

    /// Change the voice choices made in the settings window.
    pub fn update_voice(&self, change: impl FnOnce(&mut config::State)) {
        let mut inner = self.inner.lock().unwrap();
        change(&mut inner.state);
        inner.state.save(&self.data_dir);
        self.revoice.store(true, Ordering::SeqCst);
    }

    /// Remember a model added from the settings window and switch to it.
    pub fn add_model(&self, name: String, model: config::ModelConfig) {
        self.update_voice(|state| {
            state.models.retain(|m| m.name != name);
            state.models.push(config::SavedModel {
                name: name.clone(),
                model,
            });
            state.voice.model = name;
        });
    }

    pub fn remove_model(&self, name: &str) {
        self.update_voice(|state| {
            state.models.retain(|m| m.name != name);
            if state.voice.model == name {
                state.voice.model.clear();
            }
        });
    }

    fn react(&self, event: &str) {
        self.reactions.lock().unwrap().push(event.to_owned());
    }

    pub fn save_position(&self, x: i32, y: i32) {
        let mut inner = self.inner.lock().unwrap();
        inner.state.position = Some((x, y));
        inner.state.save(&self.data_dir);
    }
}

struct Files {
    config: Config,
    locales: Locales,
    characters: Vec<Entry>,
    problem: Option<String>,
}

fn load_files(data_dir: &std::path::Path) -> Files {
    let (config, config_problem) = Config::load(data_dir);
    let locales = Locales::load(Some(&data_dir.join("locales")));
    let (characters, character_warnings) = character::list(Some(&data_dir.join("characters")));
    let problem = config_problem
        .or_else(|| locales.warnings.first().cloned())
        .or_else(|| character_warnings.first().cloned());
    Files {
        config,
        locales,
        characters,
        problem,
    }
}

/// Background loop: read new transcript events, pick what to say, hand it to the voice.
fn brain(app: Arc<App>) {
    let dirs = config::claude_dirs(&app.inner.lock().unwrap().config.claude_dirs);
    let mut watcher = Watcher::new(dirs.iter().map(|d| d.join("projects")).collect());
    let mut monitor = Monitor::new(dirs.iter().map(|d| d.join("sessions")).collect());
    let mut commentator = Commentator::new(app.inner.lock().unwrap().locale());
    let started = Instant::now();
    while !app.quit.load(Ordering::SeqCst) {
        let reload = app.reload.swap(false, Ordering::SeqCst);
        let relocale = app.relocale.swap(false, Ordering::SeqCst);
        let revoice = app.revoice.swap(false, Ordering::SeqCst);
        if reload || relocale || revoice {
            let mut inner = app.inner.lock().unwrap();
            if reload {
                let files = load_files(&app.data_dir);
                inner
                    .announcer
                    .set_progress_interval(files.config.progress_seconds as f64);
                (inner.config, inner.locales, inner.characters, inner.problem) =
                    (files.config, files.locales, files.characters, files.problem);
                app.recharacter.store(true, Ordering::SeqCst);
            }
            commentator.set_locale(inner.locale());
            let (voice, language) = inner.voice_settings();
            app.voice.configure(voice, language);
        }

        let now = started.elapsed().as_secs_f64();
        let mut events = watcher.poll();
        let rules = app.inner.lock().unwrap().config.attention.clone();
        events.extend(
            monitor
                .poll(now, &rules, |session| watcher.liveliness(session))
                .into_iter()
                .map(|activity| (Category::Attention, activity)),
        );
        let mut inner = app.inner.lock().unwrap();
        for (category, activity) in events {
            app.react(commentary::reaction_key(activity.action));
            commentator.observe(category, &activity);
            inner.announcer.accept(category, activity, now);
        }
        if app.demo.swap(false, Ordering::SeqCst) {
            app.voice.stop();
            inner.active = None;
            app.voice.say(commentator.demo());
        } else if app.voice.is_idle() {
            inner.active = None;
            if let Some((category, batch)) = inner.announcer.next_report(now) {
                inner.active = Some(category);
                // React again as the line starts, so the face matches what is said.
                app.react(commentary::reaction_key(batch.latest.action));
                let line = commentator.describe(category, &batch);
                // Visible when stderr is redirected, e.g. `agent-snitch 2> gecko.log`.
                eprintln!("[{}] {line}", category.key());
                if category == Category::Attention {
                    app.voice.call(line);
                } else {
                    app.voice.say(line);
                }
            }
        }
        drop(inner);
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// `--sheet <character> <out.png> [scale] [expression]`: every expression of a character
/// in one picture, for checking its art, or just the one named on a transparent
/// background. The character is a built-in id, a user character id, or a folder.
fn render_sheet(args: &[String]) -> Result<(), String> {
    let [id, out, rest @ ..] = args else {
        return Err(
            "usage: agent-snitch --sheet <character id or folder> <out.png> [scale] [expression]"
                .into(),
        );
    };
    let scale: f32 = rest.first().and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let folder = std::path::Path::new(id);
    let (entries, warnings) = if folder.join("character.toml").exists() {
        let parent = folder.parent().unwrap_or(std::path::Path::new("."));
        let (entries, warnings) = character::list(Some(parent));
        let name = folder
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let entries = entries.into_iter().filter(|e| e.id == name).collect();
        (entries, warnings)
    } else {
        character::list(Some(&config::data_dir().join("characters")))
    };
    let name = folder.file_name().and_then(|n| n.to_str()).unwrap_or(id);
    let entry = entries
        .iter()
        .find(|e| e.id == name)
        .ok_or_else(|| format!("no character {id}; {warnings:?}"))?;
    let mut character = character::Character::load(entry, scale)?;
    let picture = match rest.get(1) {
        Some(name) if character.spec.expressions.contains_key(name) => {
            let pose = character.expression_pose(name);
            let mut canvas = resvg::tiny_skia::Pixmap::new(character.width, character.height)
                .ok_or("character is too large")?;
            character.render(&pose, &mut canvas);
            canvas
        }
        Some(name) => return Err(format!("no expression {name}")),
        None => character.sheet(),
    };
    picture.save_png(out).map_err(|e| e.to_string())
}

/// The report kinds switched on in `state`.
fn enabled_kinds(state: &State) -> std::collections::HashSet<Category> {
    Category::ALL
        .into_iter()
        .filter(|c| state.enabled.iter().any(|k| k == c.key()))
        .collect()
}

/// Report kinds added in a newer version start out as the defaults say, without
/// touching the user's choices for the kinds they already know.
fn switch_on_new_kinds(state: &mut State) {
    const FIRST_RELEASE: [&str; 4] = ["progress", "error", "detail", "done"];
    let defaults = State::default().enabled;
    let known: Vec<String> = if state.known.is_empty() {
        FIRST_RELEASE.map(String::from).to_vec()
    } else {
        state.known.clone()
    };
    for category in Category::ALL {
        let key = category.key().to_owned();
        if !known.contains(&key) && defaults.contains(&key) && !state.enabled.contains(&key) {
            state.enabled.push(key);
        }
    }
    state.known = Category::ALL.map(|c| c.key().to_owned()).to_vec();
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(index) = args.iter().position(|a| a == "--sheet") {
        if let Err(error) = render_sheet(&args[index + 1..]) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    let demo = std::env::args().any(|a| a == "--demo");
    #[cfg(windows)]
    if !demo && !overlay::claim_single_instance() {
        return; // Gecko is already on screen.
    }
    let data_dir = config::data_dir();
    let Files {
        config,
        locales,
        characters,
        problem,
    } = load_files(&data_dir);
    let mut state = State::load(&data_dir);
    switch_on_new_kinds(&mut state);
    state.save(&data_dir);
    if let Some(index) = args.iter().position(|a| a == "--lang")
        && let Some(code) = args.get(index + 1)
    {
        state.language = code.clone();
    }

    let mut announcer = Announcer::new(config.progress_seconds as f64);
    announcer.enabled = enabled_kinds(&state);
    let inner = Inner {
        announcer,
        active: None,
        state,
        config,
        locales,
        characters,
        problem,
    };
    let (voice_config, language) = inner.voice_settings();

    if demo {
        // Say one demo line and exit; handy for trying a voice or a locale.
        let mut commentator = Commentator::new(inner.locale());
        let voice = Voice::spawn(voice_config, language);
        voice.say(commentator.demo());
        voice.wait();
        if let voice::Status::Unsupported(_) | voice::Status::Failed(_) = voice.status() {
            eprintln!("{:?}", voice.status());
            std::process::exit(1);
        }
        return;
    }

    let app = Arc::new(App {
        data_dir,
        voice: Voice::spawn(voice_config, language),
        inner: Mutex::new(inner),
        quit: AtomicBool::new(false),
        demo: AtomicBool::new(false),
        reload: AtomicBool::new(false),
        relocale: AtomicBool::new(false),
        revoice: AtomicBool::new(false),
        recharacter: AtomicBool::new(false),
        reactions: Mutex::new(Vec::new()),
    });
    let worker = {
        let app = app.clone();
        std::thread::Builder::new()
            .name("brain".into())
            .spawn(move || brain(app))
            .unwrap()
    };

    #[cfg(windows)]
    overlay::run(app.clone());

    app.quit.store(true, Ordering::SeqCst);
    let _ = worker.join();
    app.voice.stop();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_kinds_start_on_but_old_choices_stay() {
        let mut upgraded = State {
            enabled: vec!["error".into()],
            ..State::default()
        };
        upgraded.known.clear();
        switch_on_new_kinds(&mut upgraded);
        assert_eq!(upgraded.enabled, ["error", "attention"]);
        assert_eq!(upgraded.known.len(), Category::ALL.len());

        upgraded.enabled.retain(|k| k != "attention");
        switch_on_new_kinds(&mut upgraded);
        assert_eq!(upgraded.enabled, ["error"], "switched off on purpose");
    }
}
