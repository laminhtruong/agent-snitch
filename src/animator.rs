//! Turns what is going on (talking, reactions, the mouse, being dragged, idling) into a
//! `Pose` each frame: blinks, glances, lip-sync, squash and stretch.

use std::f32::consts::TAU;

use crate::character::{Pose, Spec};

/// What the animator is told each frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Inputs {
    /// Seconds since start.
    pub now: f64,
    /// Loudness of the line being spoken, 0..1, or `None` when quiet.
    pub loudness: Option<f32>,
    /// Mouse pointer relative to the eyes, in screen pixels.
    pub pointer: (f32, f32),
    pub dragging: bool,
}

struct Reaction {
    expression: String,
    started: f64,
    until: f64,
    priority: i32,
}

pub struct Animator {
    reaction: Option<Reaction>,
    next_blink: f64,
    blink_started: Option<f64>,
    look: (f32, f32),
    glance: (f32, f32),
    next_glance: f64,
    pointer: (f32, f32),
    pointer_moved: f64,
    loudness: f32,
    last_activity: f64,
    last_frame: f64,
    was_dragging: bool,
}

/// After this long without the mouse moving, the eyes wander on their own.
const POINTER_IDLE: f64 = 4.0;

impl Animator {
    pub fn new() -> Self {
        Self {
            reaction: None,
            next_blink: 1.5,
            blink_started: None,
            look: (0.0, 0.0),
            glance: (0.0, 0.0),
            next_glance: 0.0,
            pointer: (f32::MAX, f32::MAX),
            pointer_moved: 0.0,
            loudness: 0.0,
            last_activity: 0.0,
            last_frame: 0.0,
            was_dragging: false,
        }
    }

    fn sleeping(&self, spec: &Spec, now: f64) -> bool {
        spec.expressions.contains_key("sleepy")
            && now - self.last_activity > spec.sleep_after.max(10.0) as f64
    }

    /// Something happened (`read`, `test_error`, `poke`, ...). Unknown events are ignored.
    pub fn react(&mut self, spec: &Spec, event: &str, now: f64) {
        let woke = self.sleeping(spec, now);
        self.last_activity = now;
        let event = if woke && spec.reactions.contains_key("wake") && event != "poke" {
            "wake"
        } else {
            event
        };
        let Some(name) = spec.reactions.get(event) else {
            return;
        };
        let Some(expression) = spec.expressions.get(name) else {
            return;
        };
        if let Some(current) = &self.reaction
            && now < current.until
            && current.priority > expression.priority
        {
            return;
        }
        self.reaction = Some(Reaction {
            expression: name.clone(),
            started: now,
            until: now + expression.hold.max(0.1) as f64,
            priority: expression.priority,
        });
    }

    /// The pose for this frame, and whether something is moving fast enough to need a
    /// high frame rate.
    pub fn pose(&mut self, spec: &Spec, input: Inputs) -> (Pose, bool) {
        let now = input.now;
        let dt = (now - self.last_frame).clamp(0.0, 0.25) as f32;
        self.last_frame = now;

        if input.dragging != self.was_dragging {
            self.was_dragging = input.dragging;
            self.react(spec, if input.dragging { "drag" } else { "drop" }, now);
        }
        if input.loudness.is_some() {
            self.last_activity = now;
        }
        if self.reaction.as_ref().is_some_and(|r| {
            now >= r.until && !(input.dragging && r.expression == reaction_name(spec, "drag"))
        }) {
            self.reaction = None;
        }

        let talking = input.loudness.is_some();
        let base = match &self.reaction {
            Some(reaction) => reaction.expression.as_str(),
            None if self.sleeping(spec, now) && !talking => "sleepy",
            None if talking && spec.expressions.contains_key("talk") => "talk",
            None => "idle",
        };
        let expression = spec.expression(base);
        let since = self.reaction.as_ref().map_or(now, |r| now - r.started) as f32;

        // Eyes: blink now and then, but only plain eyes (with pupils); blinking star or
        // spiral eyes would flash plain ones.
        let mut eyes = expression.eyes.clone();
        let plain = spec.pupils.show_with.contains(&eyes);
        if !plain {
            self.blink_started = None;
        }
        if expression.blink && plain && !spec.blink.frames.is_empty() {
            if self.blink_started.is_none() && now >= self.next_blink {
                self.blink_started = Some(now);
                let [low, high] = spec.blink.every;
                let mut wait = low as f64 + fastrand::f64() * (high - low).max(0.0) as f64;
                if fastrand::u8(..) < 40 {
                    wait = 0.25; // a double blink
                }
                self.next_blink = now + wait;
            }
            if let Some(started) = self.blink_started {
                let frame = ((now - started) / spec.blink.frame.max(0.01) as f64) as usize;
                match spec.blink.frames.get(frame) {
                    Some(state) => eyes = state.clone(),
                    None => self.blink_started = None,
                }
            }
        }

        // Pupils: follow the mouse while it moves, otherwise glance around now and then.
        if (input.pointer.0 - self.pointer.0).abs() + (input.pointer.1 - self.pointer.1).abs() > 2.0
        {
            self.pointer = input.pointer;
            self.pointer_moved = now;
        }
        let target = if now - self.pointer_moved < POINTER_IDLE {
            let (x, y) = input.pointer;
            let distance = (x * x + y * y).sqrt();
            let reach = distance / (distance + 120.0);
            if distance > 1.0 {
                (x / distance * reach, y / distance * reach)
            } else {
                (0.0, 0.0)
            }
        } else {
            if now >= self.next_glance {
                self.glance = if fastrand::bool() {
                    (0.0, 0.0)
                } else {
                    (fastrand::f32() * 2.0 - 1.0, fastrand::f32() * 1.2 - 0.6)
                };
                self.next_glance = now + 1.5 + fastrand::f64() * 3.0;
            }
            self.glance
        };
        let ease = (dt * 14.0).min(1.0);
        self.look.0 += (target.0 - self.look.0) * ease;
        self.look.1 += (target.1 - self.look.1) * ease;

        // Mouth: loudness picks a talk mouth; quiet moments show the expression's mouth.
        let level = input.loudness.unwrap_or(0.0);
        let rate = if level > self.loudness { 30.0 } else { 12.0 };
        self.loudness += (level - self.loudness) * (dt * rate).min(1.0);
        let mouths = &spec.talk.mouths;
        let mouth = if talking && self.loudness > 0.12 && !mouths.is_empty() {
            let index = ((self.loudness - 0.12) / 0.88 * mouths.len() as f32) as usize;
            mouths[index.min(mouths.len() - 1)].clone()
        } else {
            expression.mouth.clone()
        };

        // Body: breathe, then add the expression's motion and a little talking bounce.
        let t = now as f32;
        let mut stretch = 1.0 + 0.012 * (t * TAU / 3.2).sin();
        let mut tilt = 0.0;
        let mut shift = (0.0f32, 0.0f32);
        let mut lively = talking || self.blink_started.is_some();
        let hold = expression.hold.max(0.1);
        let fade = (1.0 - since / hold).clamp(0.0, 1.0);
        match expression.motion.as_str() {
            "hop" => {
                let hop = (since * 2.6).fract();
                let height = 4.0 * hop * (1.0 - hop);
                shift.1 = -0.09 * height * fade;
                stretch += if hop < 0.15 || hop > 0.9 { -0.08 } else { 0.05 } * fade;
                lively = true;
            }
            "bounce" => {
                stretch += 0.05 * (since * 9.0).sin() * fade;
                lively = true;
            }
            "jolt" => {
                let up = (since / 0.35).min(1.0);
                shift.1 = -0.12 * (up * std::f32::consts::PI).sin().max(0.0);
                shift.0 = 0.012 * (since * 55.0).sin() * fade;
                stretch += if since < 0.08 {
                    -0.1
                } else {
                    0.06 * (1.0 - up)
                };
                lively = true;
            }
            "shake" => {
                shift.0 = 0.025 * (since * 45.0).sin() * fade;
                lively = true;
            }
            "wiggle" => {
                tilt = 7.0 * (since * 9.0).sin() * fade;
                lively = true;
            }
            "bob" => {
                shift.1 = -0.015 * (since * 7.0).sin().abs() * fade;
                lively = true;
            }
            "dangle" => {
                tilt = 10.0 * (t * 4.5).sin();
                stretch = 1.06;
                shift.1 = -0.04;
                lively = true;
            }
            "droop" => {
                stretch = 0.975 + 0.02 * (t * TAU / 4.5).sin();
            }
            _ => {}
        }
        if talking {
            stretch += 0.035 * self.loudness;
            tilt += 2.0 * (t * 2.1).sin();
        }
        // The eyes are still catching up with where they want to look.
        if (target.0 - self.look.0).abs() + (target.1 - self.look.1).abs() > 0.03 {
            lively = true;
        }
        let mut extras = expression.extras.clone();
        extras.dedup();
        // Round to steps of about a pixel, so frames that would look the same are skipped.
        let snap = |value: f32, step: f32| {
            let value = if value.is_finite() { value } else { 0.0 };
            (value / step).round() * step
        };
        (
            Pose {
                eyes,
                look: (snap(self.look.0, 0.05), snap(self.look.1, 0.05)),
                mouth,
                extras,
                stretch: if stretch.is_finite() {
                    snap(stretch, 0.004)
                } else {
                    1.0
                },
                tilt: snap(tilt, 0.25),
                shift: (snap(shift.0, 0.002), snap(shift.1, 0.002)),
            },
            lively,
        )
    }
}

fn reaction_name<'a>(spec: &'a Spec, event: &str) -> &'a str {
    spec.reactions.get(event).map_or("", String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> Spec {
        toml::from_str(
            r#"
            name = { en = "Test" }
            [blink]
            frames = []
            [expressions.idle]
            [expressions.sleepy]
            eyes = "closed"
            [expressions.shocked]
            eyes = "wide"
            mouth = "o"
            motion = "jolt"
            priority = 3
            [expressions.curious]
            hold = 1.0
            [reactions]
            test_error = "shocked"
            read = "curious"
            "#,
        )
        .unwrap()
    }

    fn inputs(now: f64) -> Inputs {
        Inputs {
            now,
            ..Default::default()
        }
    }

    #[test]
    fn stronger_reactions_are_not_interrupted() {
        let spec = spec();
        let mut animator = Animator::new();
        animator.react(&spec, "test_error", 1.0);
        animator.react(&spec, "read", 1.5);
        assert_eq!(animator.pose(&spec, inputs(1.6)).0.mouth, "o");
        assert_eq!(animator.pose(&spec, inputs(4.0)).0.mouth, "closed");
    }

    #[test]
    fn talking_opens_the_mouth_with_loudness() {
        let spec = spec();
        let mut animator = Animator::new();
        let mut pose = animator.pose(&spec, inputs(0.0)).0;
        for step in 1..20 {
            pose = animator
                .pose(
                    &spec,
                    Inputs {
                        loudness: Some(1.0),
                        ..inputs(step as f64 * 0.03)
                    },
                )
                .0;
        }
        assert_eq!(pose.mouth, "wide");
    }

    #[test]
    fn falls_asleep_when_nothing_happens() {
        let spec = spec();
        let mut animator = Animator::new();
        assert_eq!(animator.pose(&spec, inputs(1000.0)).0.eyes, "closed");
        animator.react(&spec, "read", 1000.0);
        assert_eq!(animator.pose(&spec, inputs(1002.0)).0.eyes, "open");
    }
}
