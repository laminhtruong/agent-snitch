//! Characters: a folder of layered art plus a `character.toml` that says how to animate it.
//!
//! Every part is drawn on the same canvas as `body` (same SVG viewBox, or same PNG size),
//! so parts line up without coordinates. By convention:
//!
//! ```text
//! character.toml
//! body.svg | body.png          required
//! eyes/<name>.svg|png          eye states (open, half, closed, happy, ...)
//! pupils.svg|png               optional, moved to look at the mouse pointer
//! lids/<name>.svg|png          optional, drawn over the pupils for eye state <name>
//! mouth/<name>.svg|png         mouth shapes (closed, small, open, wide, ...)
//! extras/<name>.svg|png        props shown by expressions (sweat, zzz, sparkles, ...)
//! ```
//!
//! Built-in characters live in `characters/` in the repository and are compiled in; the
//! user's own go in `%APPDATA%\AgentSnitch\characters\<id>\` and win over a built-in one
//! with the same id. A missing part falls back (see `fallback`) instead of failing.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use resvg::tiny_skia::{self, FilterQuality, Pixmap, PixmapPaint, Transform};
use serde::Deserialize;

const BUILT_IN: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/characters.rs"));

/// Room around the art so the character can hop, lean and shake without being cut off,
/// as fractions of the art size.
pub const PAD_SIDE: f32 = 0.14;
pub const PAD_TOP: f32 = 0.22;
pub const PAD_BOTTOM: f32 = 0.03;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    /// Display name per locale code; `en` (or the first entry) is the fallback.
    pub name: HashMap<String, String>,
    /// On-screen height of the art in pixels at 100% display scaling.
    #[serde(default = "default_height")]
    pub height: f32,
    #[serde(default)]
    pub pupils: Pupils,
    #[serde(default)]
    pub blink: Blink,
    #[serde(default)]
    pub talk: Talk,
    /// Seconds without any activity before the `sleepy` expression (if any) kicks in.
    #[serde(default = "default_sleep_after")]
    pub sleep_after: f32,
    pub expressions: HashMap<String, Expression>,
    /// Event → expression name. Events: read, search, edit, shell, test, test_ok,
    /// test_error, error, web, spawn, done, poke, drag, drop, wake, waiting (the agent needs you), stuck.
    #[serde(default)]
    pub reactions: HashMap<String, String>,
    /// How the character would like to sound. The settings window's choices win.
    #[serde(default)]
    pub voice: Voice,
    /// Id of the character that appears beside this one while a subagent works.
    #[serde(default)]
    pub sidekick: Option<String>,
}

/// A character's suggested voice. `speaker` is used with the voices that number their
/// speakers 0 to 9 (Supertonic and babble); `speed` and `pitch` with any voice.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Voice {
    pub speaker: Option<i32>,
    pub speed: Option<f32>,
    pub pitch: Option<f32>,
}

fn default_height() -> f32 {
    150.0
}

fn default_sleep_after() -> f32 {
    240.0
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Pupils {
    /// Point the eyes look from, in art units (viewBox or PNG pixels).
    pub center: [f32; 2],
    /// Furthest the pupils move, in art units.
    pub range: [f32; 2],
    /// Eye states that show the pupils.
    pub show_with: Vec<String>,
}

impl Default for Pupils {
    fn default() -> Self {
        Self {
            center: [0.0, 0.0],
            range: [0.0, 0.0],
            show_with: vec!["open".into()],
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Blink {
    /// Eye states played in order, each for `frame` seconds.
    pub frames: Vec<String>,
    pub frame: f32,
    /// Seconds between blinks, picked at random in this range.
    pub every: [f32; 2],
}

impl Default for Blink {
    fn default() -> Self {
        Self {
            frames: vec!["half".into(), "closed".into(), "half".into()],
            frame: 0.045,
            every: [2.0, 6.0],
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Talk {
    /// Mouths from quiet to loud; silence shows the expression's own mouth.
    pub mouths: Vec<String>,
}

impl Default for Talk {
    fn default() -> Self {
        Self {
            mouths: vec!["small".into(), "open".into(), "wide".into()],
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expression {
    #[serde(default = "default_eyes")]
    pub eyes: String,
    #[serde(default = "default_mouth")]
    pub mouth: String,
    #[serde(default)]
    pub extras: Vec<String>,
    /// none, hop, jolt, shake, wiggle, bob, droop, dangle, bounce.
    #[serde(default)]
    pub motion: String,
    /// Seconds a reaction lasts.
    #[serde(default = "default_hold")]
    pub hold: f32,
    /// A reaction does not replace a running one with a higher priority.
    #[serde(default = "default_priority")]
    pub priority: i32,
    /// Blink while this expression shows.
    #[serde(default = "default_true")]
    pub blink: bool,
}

fn default_eyes() -> String {
    "open".into()
}
fn default_mouth() -> String {
    "closed".into()
}
fn default_hold() -> f32 {
    2.5
}
fn default_priority() -> i32 {
    1
}
fn default_true() -> bool {
    true
}

impl Spec {
    pub fn display_name(&self, locale: &str) -> &str {
        self.name
            .get(locale)
            .or_else(|| self.name.get("en"))
            .or_else(|| self.name.values().next())
            .map(String::as_str)
            .unwrap_or("?")
    }

    pub fn expression(&self, name: &str) -> &Expression {
        self.expressions
            .get(name)
            .or_else(|| self.expressions.get("idle"))
            .expect("checked on load: idle exists")
    }
}

/// Where a character's files come from.
#[derive(Clone, Debug)]
pub enum Source {
    BuiltIn(String),
    Folder(PathBuf),
}

impl Source {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        match self {
            Source::BuiltIn(id) => {
                let full = format!("{id}/{path}");
                BUILT_IN
                    .iter()
                    .find(|(name, _)| *name == full)
                    .map(|(_, bytes)| bytes.to_vec())
            }
            Source::Folder(dir) => std::fs::read(dir.join(path)).ok(),
        }
    }
}

/// A character that can be chosen from the menu.
#[derive(Clone, Debug)]
pub struct Entry {
    pub id: String,
    pub spec: Spec,
    pub source: Source,
}

/// Built-in characters plus the user's, sorted by id, and problems found on the way.
pub fn list(user_dir: Option<&Path>) -> (Vec<Entry>, Vec<String>) {
    let mut entries: Vec<Entry> = Vec::new();
    let mut warnings = Vec::new();
    let mut add = |id: String, source: Source, text: Option<Vec<u8>>| {
        let Some(text) = text else { return };
        let parsed = String::from_utf8(text)
            .map_err(|e| e.to_string())
            .and_then(|t| toml::from_str::<Spec>(&t).map_err(|e| e.message().to_owned()))
            .and_then(|spec| {
                if spec.expressions.contains_key("idle") {
                    Ok(spec)
                } else {
                    Err("needs an [expressions.idle] table".into())
                }
            });
        match parsed {
            Ok(spec) => {
                entries.retain(|e| e.id != id);
                entries.push(Entry { id, spec, source });
            }
            Err(error) => warnings.push(format!("characters/{id}: {error}")),
        }
    };
    let mut ids: Vec<&str> = BUILT_IN
        .iter()
        .filter_map(|(name, _)| name.strip_suffix("/character.toml"))
        .collect();
    ids.dedup();
    for id in ids {
        let source = Source::BuiltIn(id.to_owned());
        let text = source.read("character.toml");
        add(id.to_owned(), source, text);
    }
    let folders = user_dir
        .and_then(|dir| std::fs::read_dir(dir).ok())
        .into_iter()
        .flatten()
        .flatten();
    for entry in folders {
        let path = entry.path();
        let Some(id) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
            continue;
        };
        if path.join("character.toml").exists() {
            let text = std::fs::read(path.join("character.toml")).ok();
            add(id, Source::Folder(path), text);
        }
    }
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    (entries, warnings)
}

/// What to draw this frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pose {
    pub eyes: String,
    /// Pupil offset, -1..1 on each axis.
    pub look: (f32, f32),
    pub mouth: String,
    pub extras: Vec<String>,
    /// Vertical stretch around the feet: 1 is none, below 1 squashes.
    pub stretch: f32,
    /// Lean in degrees, around the feet.
    pub tilt: f32,
    /// Offset as fractions of the art height (negative `y` is up).
    pub shift: (f32, f32),
}

/// One rasterised part, cropped to its visible pixels.
struct Part {
    pixmap: Pixmap,
    x: i32,
    y: i32,
}

/// A character rasterised at one display scale.
pub struct Character {
    pub spec: Spec,
    /// Art size in pixels at this scale.
    pub art_width: u32,
    pub art_height: u32,
    /// Whole canvas, art plus padding.
    pub width: u32,
    pub height: u32,
    /// Pixels per art unit.
    pub scale: f32,
    parts: HashMap<String, Part>,
    layer: Pixmap,
}

enum Art {
    Svg(Box<resvg::usvg::Tree>),
    Png(Pixmap),
}

impl Art {
    fn size(&self) -> (f32, f32) {
        match self {
            Art::Svg(tree) => (tree.size().width(), tree.size().height()),
            Art::Png(pixmap) => (pixmap.width() as f32, pixmap.height() as f32),
        }
    }
}

fn load_art(source: &Source, stem: &str) -> Result<Option<Art>, String> {
    if let Some(bytes) = source.read(&format!("{stem}.svg")) {
        let tree = resvg::usvg::Tree::from_data(&bytes, &resvg::usvg::Options::default())
            .map_err(|e| format!("{stem}.svg: {e}"))?;
        return Ok(Some(Art::Svg(Box::new(tree))));
    }
    if let Some(bytes) = source.read(&format!("{stem}.png")) {
        let pixmap = Pixmap::decode_png(&bytes).map_err(|e| format!("{stem}.png: {e}"))?;
        return Ok(Some(Art::Png(pixmap)));
    }
    Ok(None)
}

/// Halve a picture with a 2×2 box filter; repeated, this downsizes big PNGs cleanly.
fn halve(pixmap: &Pixmap) -> Pixmap {
    let (w, h) = (pixmap.width().div_ceil(2), pixmap.height().div_ceil(2));
    let mut out = Pixmap::new(w.max(1), h.max(1)).unwrap();
    let source = pixmap.data();
    let stride = pixmap.width() as usize * 4;
    let (sw, sh) = (pixmap.width() as usize, pixmap.height() as usize);
    let target = out.data_mut();
    for y in 0..h as usize {
        for x in 0..w as usize {
            for c in 0..4 {
                let mut sum = 0u32;
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (sx, sy) = ((2 * x + dx).min(sw - 1), (2 * y + dy).min(sh - 1));
                    sum += source[sy * stride + sx * 4 + c] as u32;
                }
                target[(y * w as usize + x) * 4 + c] = ((sum + 2) / 4) as u8;
            }
        }
    }
    out
}

/// Draw `art` onto a canvas of `width`×`height`, stretched to fill it.
fn rasterise(art: &Art, width: u32, height: u32) -> Pixmap {
    let mut canvas = Pixmap::new(width, height).unwrap();
    let (art_width, art_height) = art.size();
    let (sx, sy) = (width as f32 / art_width, height as f32 / art_height);
    match art {
        Art::Svg(tree) => {
            resvg::render(tree, Transform::from_scale(sx, sy), &mut canvas.as_mut());
        }
        Art::Png(pixmap) => {
            let mut source = pixmap.clone();
            while source.width() >= width * 2 && source.height() >= height * 2 {
                source = halve(&source);
            }
            let paint = PixmapPaint {
                quality: FilterQuality::Bicubic,
                ..Default::default()
            };
            let transform = Transform::from_scale(
                width as f32 / source.width() as f32,
                height as f32 / source.height() as f32,
            );
            canvas.draw_pixmap(0, 0, source.as_ref(), &paint, transform, None);
        }
    }
    canvas
}

/// Cut a canvas down to its non-transparent pixels. `None` if it is empty.
fn crop(canvas: Pixmap) -> Option<Part> {
    let (w, h) = (canvas.width() as usize, canvas.height() as usize);
    let alpha = |x: usize, y: usize| canvas.data()[(y * w + x) * 4 + 3];
    let rows: Vec<usize> = (0..h)
        .filter(|&y| (0..w).any(|x| alpha(x, y) > 0))
        .collect();
    let (&top, &bottom) = (rows.first()?, rows.last()?);
    let columns: Vec<usize> = (0..w)
        .filter(|&x| (top..=bottom).any(|y| alpha(x, y) > 0))
        .collect();
    let (&left, &right) = (columns.first()?, columns.last()?);
    let rect = tiny_skia::IntRect::from_ltrb(
        left as i32,
        top as i32,
        right as i32 + 1,
        bottom as i32 + 1,
    )?;
    Some(Part {
        pixmap: canvas.clone_rect(rect)?,
        x: left as i32,
        y: top as i32,
    })
}

impl Character {
    /// Rasterise every part for a display where 1.0 is 100% scaling.
    pub fn load(entry: &Entry, display_scale: f32) -> Result<Self, String> {
        let source = &entry.source;
        let spec = entry.spec.clone();
        let body = load_art(source, "body")?.ok_or("body.svg or body.png is missing")?;
        let (unit_width, unit_height) = body.size();
        let scale = spec.height.clamp(40.0, 600.0) * display_scale / unit_height;
        let art_width = (unit_width * scale).round().max(1.0) as u32;
        let art_height = (unit_height * scale).round().max(1.0) as u32;

        let mut names: Vec<String> = vec!["body".into(), "pupils".into()];
        let mut want = |folder: &str, name: &str| {
            let stem = format!("{folder}/{name}");
            if !names.contains(&stem) {
                names.push(stem);
            }
        };
        for frame in &spec.blink.frames {
            want("eyes", frame);
            want("lids", frame);
        }
        for mouth in &spec.talk.mouths {
            want("mouth", mouth);
        }
        for expression in spec.expressions.values() {
            want("eyes", &expression.eyes);
            want("lids", &expression.eyes);
            want("mouth", &expression.mouth);
            for extra in &expression.extras {
                want("extras", extra);
            }
        }

        let mut parts = HashMap::new();
        for stem in names {
            let art = if stem == "body" { Some(&body) } else { None };
            let loaded;
            let art = match art {
                Some(art) => art,
                None => match load_art(source, &stem)? {
                    Some(art) => {
                        loaded = art;
                        &loaded
                    }
                    None => continue,
                },
            };
            if let Some(part) = crop(rasterise(art, art_width, art_height)) {
                parts.insert(stem, part);
            }
        }

        let width = (art_width as f32 * (1.0 + 2.0 * PAD_SIDE)).round() as u32;
        let height = (art_height as f32 * (1.0 + PAD_TOP + PAD_BOTTOM)).round() as u32;
        Ok(Self {
            spec,
            art_width,
            art_height,
            width,
            height,
            scale,
            parts,
            layer: Pixmap::new(art_width, art_height).unwrap(),
        })
    }

    /// Where the pupils' centre is on the canvas, in pixels (before any motion).
    pub fn eye_point(&self) -> (f32, f32) {
        let [x, y] = self.spec.pupils.center;
        (
            self.art_width as f32 * PAD_SIDE + x * self.scale,
            self.art_height as f32 * PAD_TOP + y * self.scale,
        )
    }

    fn part(&self, folder: &str, name: &str) -> Option<&Part> {
        let lookup = |name: &str| self.parts.get(&format!("{folder}/{name}"));
        lookup(name).or_else(|| fallback(folder, name).iter().find_map(|n| lookup(n)))
    }

    /// Draw `pose` onto `canvas` (which must be `width`×`height`), clearing it first.
    pub fn render(&mut self, pose: &Pose, canvas: &mut Pixmap) {
        let plain = PixmapPaint::default();
        let mut layer = std::mem::replace(&mut self.layer, Pixmap::new(1, 1).unwrap());
        layer.fill(tiny_skia::Color::TRANSPARENT);
        let mut put = |part: Option<&Part>, dx: f32, dy: f32| {
            if let Some(part) = part {
                layer.draw_pixmap(
                    0,
                    0,
                    part.pixmap.as_ref(),
                    &PixmapPaint {
                        quality: if dx == 0.0 && dy == 0.0 {
                            FilterQuality::Nearest
                        } else {
                            FilterQuality::Bilinear
                        },
                        ..plain
                    },
                    Transform::from_translate(part.x as f32 + dx, part.y as f32 + dy),
                    None,
                );
            }
        };
        put(self.parts.get("body"), 0.0, 0.0);
        put(self.part("eyes", &pose.eyes), 0.0, 0.0);
        if self.spec.pupils.show_with.contains(&pose.eyes) {
            let [rx, ry] = self.spec.pupils.range;
            put(
                self.parts.get("pupils"),
                pose.look.0.clamp(-1.0, 1.0) * rx * self.scale,
                pose.look.1.clamp(-1.0, 1.0) * ry * self.scale,
            );
        }
        put(self.parts.get(&format!("lids/{}", pose.eyes)), 0.0, 0.0);
        put(self.part("mouth", &pose.mouth), 0.0, 0.0);
        for extra in &pose.extras {
            put(self.parts.get(&format!("extras/{extra}")), 0.0, 0.0);
        }

        canvas.fill(tiny_skia::Color::TRANSPARENT);
        let (w, h) = (self.art_width as f32, self.art_height as f32);
        let feet = (
            w * PAD_SIDE + w / 2.0 + pose.shift.0 * h,
            h * PAD_TOP + h + pose.shift.1 * h,
        );
        // Squash and stretch keep the volume roughly the same.
        let stretch = pose.stretch.clamp(0.6, 1.4);
        let widen = 1.0 / stretch.sqrt();
        let transform = Transform::from_translate(-w / 2.0, -h)
            .post_scale(widen, stretch)
            .post_rotate(pose.tilt)
            .post_translate(feet.0, feet.1);
        let still = pose.tilt == 0.0 && stretch == 1.0;
        let quality = if still && pose.shift == (0.0, 0.0) {
            FilterQuality::Nearest
        } else {
            FilterQuality::Bilinear
        };
        canvas.draw_pixmap(
            0,
            0,
            layer.as_ref(),
            &PixmapPaint { quality, ..plain },
            transform,
            None,
        );
        self.layer = layer;
    }

    /// An expression standing still, eyes front.
    pub fn expression_pose(&self, name: &str) -> Pose {
        let e = self.spec.expression(name);
        Pose {
            eyes: e.eyes.clone(),
            mouth: e.mouth.clone(),
            extras: e.extras.clone(),
            ..still_pose()
        }
    }

    /// Every expression and talk mouth side by side, for checking a character's art.
    pub fn sheet(&mut self) -> Pixmap {
        let mut poses: Vec<Pose> = Vec::new();
        let mut names: Vec<&String> = self.spec.expressions.keys().collect();
        names.sort();
        for name in names {
            poses.push(self.expression_pose(name));
        }
        let idle = self.spec.expression("idle").clone();
        for mouth in self.spec.talk.mouths.clone() {
            poses.push(Pose {
                eyes: idle.eyes.clone(),
                mouth,
                ..still_pose()
            });
        }
        for (look, eyes) in [((-1.0, -1.0), "open"), ((1.0, 1.0), "open")]
            .into_iter()
            .chain(
                self.spec
                    .blink
                    .frames
                    .clone()
                    .iter()
                    .map(|f| ((0.0, 0.0), f.as_str())),
            )
            .map(|(l, e)| (l, e.to_owned()))
            .collect::<Vec<_>>()
        {
            poses.push(Pose {
                eyes,
                look,
                mouth: idle.mouth.clone(),
                ..still_pose()
            });
        }
        let columns = 6.min(poses.len()) as u32;
        let rows = (poses.len() as u32).div_ceil(columns);
        let mut sheet = Pixmap::new(self.width * columns, self.height * rows).unwrap();
        sheet.fill(tiny_skia::Color::from_rgba8(236, 240, 244, 255));
        let mut cell = Pixmap::new(self.width, self.height).unwrap();
        for (index, pose) in poses.iter().enumerate() {
            self.render(pose, &mut cell);
            let (x, y) = (index as u32 % columns, index as u32 / columns);
            sheet.draw_pixmap(
                (x * self.width) as i32,
                (y * self.height) as i32,
                cell.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
        }
        sheet
    }
}

pub fn still_pose() -> Pose {
    Pose {
        eyes: "open".into(),
        mouth: "closed".into(),
        stretch: 1.0,
        ..Default::default()
    }
}

/// Stand-ins for a missing part, best first.
fn fallback(folder: &str, name: &str) -> &'static [&'static str] {
    match (folder, name) {
        ("eyes", "half" | "sleepy" | "focus" | "bored") => &["half", "closed", "open"],
        ("eyes", "closed" | "happy") => &["closed", "happy", "open"],
        ("eyes", _) => &["open"],
        ("mouth", "small" | "o") => &["small", "open", "closed"],
        ("mouth", "wide" | "grin" | "shout") => &["wide", "open", "smile", "closed"],
        ("mouth", "smile") => &["smile", "closed"],
        ("mouth", _) => &["closed"],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_characters_load_and_render() {
        let (entries, warnings) = list(None);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(entries.iter().any(|e| e.id == "gecko"));
        for entry in &entries {
            let mut character = Character::load(entry, 1.0).unwrap();
            assert!(character.parts.contains_key("body"), "{}", entry.id);
            for (name, expression) in &character.spec.expressions {
                assert!(
                    character.part("eyes", &expression.eyes).is_some(),
                    "{}: {name} eyes",
                    entry.id
                );
                assert!(
                    character.part("mouth", &expression.mouth).is_some(),
                    "{}: {name} mouth",
                    entry.id
                );
                for extra in &expression.extras {
                    assert!(
                        character.parts.contains_key(&format!("extras/{extra}")),
                        "{}: {name} extra {extra}",
                        entry.id
                    );
                }
            }
            for target in character.spec.reactions.values() {
                assert!(
                    character.spec.expressions.contains_key(target),
                    "{}: reaction to missing {target}",
                    entry.id
                );
            }
            let mut canvas = Pixmap::new(character.width, character.height).unwrap();
            character.render(&still_pose(), &mut canvas);
            assert!(canvas.pixels().iter().any(|p| p.alpha() > 0));
        }
    }

    #[test]
    fn user_characters_override_built_in_ones() {
        let dir = std::env::temp_dir().join(format!("agent-snitch-chars-{}", std::process::id()));
        let gecko = dir.join("gecko");
        std::fs::create_dir_all(&gecko).unwrap();
        std::fs::write(
            gecko.join("character.toml"),
            "name = { en = \"Mine\" }\n[expressions.idle]\n",
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("broken")).unwrap();
        std::fs::write(dir.join("broken/character.toml"), "name = 3").unwrap();
        let (entries, warnings) = list(Some(&dir));
        std::fs::remove_dir_all(&dir).ok();
        let gecko = entries.iter().find(|e| e.id == "gecko").unwrap();
        assert_eq!(gecko.spec.display_name("vi"), "Mine");
        assert_eq!(warnings.len(), 1);
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    #[test]
    #[ignore]
    fn bench_render() {
        let (entries, _) = list(None);
        let mut c =
            Character::load(entries.iter().find(|e| e.id == "gecko").unwrap(), 1.5).unwrap();
        let mut canvas = Pixmap::new(c.width, c.height).unwrap();
        let mut pose = still_pose();
        let start = std::time::Instant::now();
        for i in 0..200 {
            pose.stretch = 1.0 + (i % 5) as f32 * 0.004;
            pose.look = (0.3, 0.1);
            c.render(&pose, &mut canvas);
        }
        eprintln!("render: {:?} per frame", start.elapsed() / 200);
    }
}
