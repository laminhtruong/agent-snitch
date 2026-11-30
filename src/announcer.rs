//! Decides when to speak and about what: batches reports of one kind, spaces each kind
//! out, drops stale news, and never tells the same action twice.

use std::collections::{HashMap, HashSet};

use crate::transcript::{Action, Activity, Category};

/// Reports of one kind gathered over a time window.
#[derive(Clone, Debug)]
pub struct Batch {
    pub latest: Activity,
    pub received: f64,
    pub counts: HashMap<Action, u32>,
}

impl Batch {
    fn new(activity: Activity, now: f64) -> Self {
        let mut batch = Self {
            latest: activity.clone(),
            received: now,
            counts: HashMap::new(),
        };
        batch.add(activity, now);
        batch
    }

    fn add(&mut self, activity: Activity, now: f64) {
        *self.counts.entry(activity.action).or_default() += 1;
        self.latest = activity;
        self.received = now;
    }

    pub fn count(&self, action: Action) -> u32 {
        self.counts.get(&action).copied().unwrap_or(0)
    }
}

pub struct Announcer {
    pub enabled: HashSet<Category>,
    interval: HashMap<Category, f64>,
    next_time: HashMap<Category, f64>,
    pending: HashMap<Category, Batch>,
}

/// Which kind goes first when several are waiting.
const PRIORITY: [Category; 5] = [
    Category::Attention,
    Category::Error,
    Category::Done,
    Category::Progress,
    Category::Detail,
];

impl Announcer {
    pub fn new(progress_seconds: f64) -> Self {
        let interval = HashMap::from([
            // Each session decides when to speak up; here only a short gap between two.
            (Category::Attention, 20.0),
            (Category::Progress, progress_seconds),
            (Category::Error, 30.0),
            (Category::Detail, 8.0),
            (Category::Done, 15.0),
        ]);
        Self {
            enabled: HashSet::from([
                Category::Attention,
                Category::Progress,
                Category::Error,
                Category::Done,
            ]),
            next_time: interval.keys().map(|&c| (c, f64::MIN)).collect(),
            interval,
            pending: HashMap::new(),
        }
    }

    pub fn set_progress_interval(&mut self, seconds: f64) {
        self.interval.insert(Category::Progress, seconds.max(5.0));
    }

    pub fn accept(&mut self, category: Category, activity: Activity, now: f64) {
        if !self.enabled.contains(&category) {
            return;
        }
        let window = self.interval[&category];
        match self.pending.get_mut(&category) {
            Some(batch)
                if now - batch.received <= window && batch.latest.session == activity.session =>
            {
                batch.add(activity, now)
            }
            _ => {
                self.pending.insert(category, Batch::new(activity, now));
            }
        }
    }

    /// Switch a kind on or off. Returns `true` when it was switched off, so a line of
    /// that kind being spoken right now can be cut.
    pub fn toggle(&mut self, category: Category) -> bool {
        if self.enabled.remove(&category) {
            self.pending.remove(&category);
            true
        } else {
            self.enabled.insert(category);
            false
        }
    }

    /// The next report due, if any. Call only while Gecko is not talking.
    pub fn next_report(&mut self, now: f64) -> Option<(Category, Batch)> {
        for category in PRIORITY {
            let Some(batch) = self.pending.get(&category) else {
                continue;
            };
            let interval = self.interval[&category];
            if now - batch.received > interval {
                // Cold news; nobody needs it any more.
                self.pending.remove(&category);
            } else if now >= self.next_time[&category] {
                let batch = self.pending.remove(&category).unwrap();
                // One action can sit in both Progress and Detail: say it only once.
                let twin = match category {
                    Category::Progress => Some(Category::Detail),
                    Category::Detail => Some(Category::Progress),
                    _ => None,
                };
                if let Some(twin) = twin
                    && self
                        .pending
                        .get(&twin)
                        .is_some_and(|other| other.latest == batch.latest)
                {
                    self.pending.remove(&twin);
                }
                self.next_time.insert(category, now + interval);
                return Some((category, batch));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn activity(action: Action, session: &str) -> Activity {
        Activity {
            session: session.into(),
            ..Activity::new(action)
        }
    }

    #[test]
    fn muting_clears_pending_reports() {
        let mut announcer = Announcer::new(60.0);
        announcer.accept(Category::Progress, Activity::new(Action::Read), 0.0);
        assert_eq!(
            announcer.next_report(0.0).unwrap().1.latest.action,
            Action::Read
        );
        announcer.accept(Category::Error, Activity::new(Action::Error), 1.0);
        announcer.accept(Category::Progress, Activity::new(Action::Edit), 2.0);
        assert!(announcer.toggle(Category::Progress));
        assert_eq!(announcer.next_report(2.0).unwrap().0, Category::Error);
        assert!(!announcer.toggle(Category::Progress));
        assert!(announcer.next_report(60.0).is_none());
    }

    #[test]
    fn batches_same_session_until_cooldown_ends() {
        let mut announcer = Announcer::new(60.0);
        announcer.accept(Category::Progress, activity(Action::Read, "a"), 0.0);
        assert!(announcer.next_report(0.0).is_some());
        announcer.accept(Category::Progress, activity(Action::Read, "b"), 5.0);
        announcer.accept(Category::Progress, activity(Action::Read, "a"), 10.0);
        announcer.accept(Category::Progress, activity(Action::Read, "a"), 11.0);
        announcer.accept(Category::Progress, activity(Action::Edit, "a"), 20.0);
        assert!(announcer.next_report(59.0).is_none());
        let (category, batch) = announcer.next_report(60.0).unwrap();
        assert_eq!(category, Category::Progress);
        assert_eq!(batch.latest.action, Action::Edit);
        assert_eq!(batch.count(Action::Read), 2);
    }

    #[test]
    fn drops_stale_reports() {
        let mut announcer = Announcer::new(60.0);
        announcer.accept(Category::Error, Activity::new(Action::Error), 0.0);
        assert!(announcer.next_report(31.0).is_none());
    }

    #[test]
    fn one_action_is_not_spoken_as_progress_and_detail() {
        let mut announcer = Announcer::new(60.0);
        announcer.toggle(Category::Detail);
        let edit = Activity::new(Action::Edit);
        announcer.accept(Category::Progress, edit.clone(), 0.0);
        announcer.accept(Category::Detail, edit.clone(), 0.0);
        assert_eq!(announcer.next_report(0.0).unwrap().1.latest, edit);
        assert!(announcer.next_report(2.0).is_none());
    }
}
