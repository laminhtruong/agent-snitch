//! The sidekick's shift: it turns up while subagents work and reports back when they are
//! done, now and then grumbling about it, more often the more it has been called on.

use std::collections::VecDeque;

use crate::transcript::{Action, Activity};

/// Subagents started within this many seconds count towards how put-upon it feels.
const MEMORY: f64 = 10.0 * 60.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mood {
    Happy,
    Tired,
    Exhausted,
}

/// What the sidekick says when its subagents are done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub mood: Mood,
    /// Subagents started lately.
    pub jobs: u32,
}

#[derive(Default)]
pub struct Shift {
    spawns: VecDeque<f64>,
    busy: bool,
}

impl Shift {
    /// Count the subagents the main agent starts.
    pub fn observe(&mut self, activity: &Activity, now: f64) {
        if activity.action == Action::Spawn && !activity.sub {
            self.spawns.push_back(now);
        }
    }

    /// Whether subagents are working now. Returns the report to give when they have
    /// just finished; `roll` (0..1, random) picks the mood.
    pub fn update(&mut self, busy: bool, now: f64, roll: f32) -> Option<Report> {
        while self.spawns.front().is_some_and(|&t| now - t > MEMORY) {
            self.spawns.pop_front();
        }
        let finished = self.busy && !busy;
        self.busy = busy;
        if !finished {
            return None;
        }
        let jobs = self.spawns.len() as u32;
        Some(Report {
            mood: mood(jobs, roll),
            jobs,
        })
    }
}

/// Grumbling is random: 40% of the time for one job, more for each job on top, at most
/// 90%. About a third of the grumbles are full-on moaning.
fn mood(jobs: u32, roll: f32) -> Mood {
    let grumble = (0.4 + 0.15 * jobs.saturating_sub(1) as f32).min(0.9);
    if roll >= grumble {
        Mood::Happy
    } else if roll < grumble * 0.35 {
        Mood::Exhausted
    } else {
        Mood::Tired
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spawn() -> Activity {
        Activity::new(Action::Spawn)
    }

    #[test]
    fn reports_once_when_the_work_ends() {
        let mut shift = Shift::default();
        shift.observe(&spawn(), 0.0);
        assert_eq!(shift.update(true, 1.0, 0.99), None);
        assert_eq!(shift.update(true, 2.0, 0.99), None);
        let report = shift.update(false, 3.0, 0.99).unwrap();
        assert_eq!((report.mood, report.jobs), (Mood::Happy, 1));
        assert_eq!(shift.update(false, 4.0, 0.99), None);
    }

    #[test]
    fn grumbles_at_random_and_more_when_overworked() {
        assert_eq!(mood(1, 0.0), Mood::Exhausted);
        assert_eq!(mood(1, 0.3), Mood::Tired);
        assert_eq!(mood(1, 0.5), Mood::Happy);
        assert_eq!(mood(3, 0.5), Mood::Tired);
        assert_eq!(mood(20, 0.89), Mood::Tired);
        assert_eq!(mood(20, 0.95), Mood::Happy);
    }

    #[test]
    fn only_the_main_agent_hands_out_jobs_and_they_are_forgotten() {
        let mut shift = Shift::default();
        let sub = Activity {
            sub: true,
            ..spawn()
        };
        shift.observe(&sub, 0.0);
        shift.observe(&spawn(), 0.0);
        shift.update(true, 1.0, 0.99);
        assert_eq!(shift.update(false, 2.0, 0.99).unwrap().jobs, 1);
        shift.update(true, 1000.0, 0.99);
        assert_eq!(shift.update(false, 1001.0, 0.99).unwrap().jobs, 0);
    }
}
