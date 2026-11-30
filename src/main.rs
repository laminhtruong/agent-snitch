//! Agent Snitch: a gecko that sits on your screen, watches your AI agents work and
//! gossips about it out loud, offline.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod announcer;
mod commentary;
mod config;
mod locale;
#[cfg(windows)]
mod overlay;
mod transcript;
mod voice;
mod watcher;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use announcer::Announcer;
use commentary::Commentator;
use config::{Config, State};
use locale::{Locale, Locales};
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
    /// The language was changed from the menu.
    pub relocale: AtomicBool,
}

pub struct Inner {
    pub announcer: Announcer,
    /// Kind of the line being spoken, so muting that kind can cut it short.
    pub active: Option<Category>,
    pub state: State,
    pub config: Config,
    pub locales: Locales,
    /// A problem with the user's files, shown in the menu.
    pub problem: Option<String>,
}

impl Inner {
    pub fn locale(&self) -> &Locale {
        self.locales.choose(&self.state.language)
    }

    fn voice_settings(&self) -> (config::VoiceConfig, String) {
        let locale = self.locale();
        (
            self.config.voice_for(&locale.code).clone(),
            locale.meta.voice_lang.clone(),
        )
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

    pub fn save_position(&self, x: i32, y: i32) {
        let mut inner = self.inner.lock().unwrap();
        inner.state.position = Some((x, y));
        inner.state.save(&self.data_dir);
    }
}

fn load_files(data_dir: &std::path::Path) -> (Config, Locales, Option<String>) {
    let (config, config_problem) = Config::load(data_dir);
    let locales = Locales::load(Some(&data_dir.join("locales")));
    let problem = config_problem.or_else(|| locales.warnings.first().cloned());
    (config, locales, problem)
}

/// Background loop: read new transcript events, pick what to say, hand it to the voice.
fn brain(app: Arc<App>) {
    let mut watcher = Watcher::new(config::claude_projects());
    let mut commentator = Commentator::new(app.inner.lock().unwrap().locale().clone());
    let started = Instant::now();
    while !app.quit.load(Ordering::SeqCst) {
        let reload = app.reload.swap(false, Ordering::SeqCst);
        if reload || app.relocale.swap(false, Ordering::SeqCst) {
            let mut inner = app.inner.lock().unwrap();
            if reload {
                let (config, locales, problem) = load_files(&app.data_dir);
                inner
                    .announcer
                    .set_progress_interval(config.progress_seconds as f64);
                (inner.config, inner.locales, inner.problem) = (config, locales, problem);
            }
            commentator.set_locale(inner.locale().clone());
            let (voice, language) = inner.voice_settings();
            app.voice.configure(voice, language);
        }

        let now = started.elapsed().as_secs_f64();
        let events = watcher.poll();
        let mut inner = app.inner.lock().unwrap();
        for (category, activity) in events {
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
                let line = commentator.describe(category, &batch);
                // Visible when stderr is redirected, e.g. `agent-snitch 2> gecko.log`.
                eprintln!("[{}] {line}", category.key());
                app.voice.say(line);
            }
        }
        drop(inner);
        std::thread::sleep(Duration::from_millis(300));
    }
}

fn main() {
    let demo = std::env::args().any(|a| a == "--demo");
    #[cfg(windows)]
    if !demo && !overlay::claim_single_instance() {
        return; // Gecko is already on screen.
    }
    let data_dir = config::data_dir();
    let (config, locales, problem) = load_files(&data_dir);
    let mut state = State::load(&data_dir);
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(index) = args.iter().position(|a| a == "--lang")
        && let Some(code) = args.get(index + 1)
    {
        state.language = code.clone();
    }

    let mut announcer = Announcer::new(config.progress_seconds as f64);
    announcer.enabled = Category::ALL
        .into_iter()
        .filter(|c| state.enabled.iter().any(|k| k == c.key()))
        .collect();
    let inner = Inner {
        announcer,
        active: None,
        state,
        config,
        locales,
        problem,
    };
    let (voice_config, language) = inner.voice_settings();

    if demo {
        // Say one demo line and exit; handy for trying a voice or a locale.
        let mut commentator = Commentator::new(inner.locale().clone());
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
