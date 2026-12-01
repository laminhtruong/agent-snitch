//! Turns a report into something to say: opener + what happened + a quip,
//! with a little memory of how each session's tests have been going.

use std::collections::HashMap;

use crate::announcer::Batch;
use crate::locale::Locale;
use crate::sidekick::{Mood, Report};
use crate::transcript::{Action, Activity, Category};

pub fn action_key(action: Action) -> &'static str {
    match action {
        Action::Read => "read",
        Action::Search => "search",
        Action::Edit => "edit",
        Action::Shell => "shell",
        Action::Test => "test",
        Action::TestOk => "test_ok",
        Action::TestError => "test_error",
        Action::Error => "error",
        Action::Web => "web",
        Action::Spawn => "spawn",
        Action::Done => "done",
        Action::WaitPermission => "waiting_permission",
        Action::WaitPlan => "waiting_plan",
        Action::WaitQuestion => "waiting_question",
        Action::StuckCommand => "stuck_command",
        Action::StuckQuiet => "stuck_quiet",
    }
}

/// The event a character reacts to; the waits and the stuck reports share one face each.
pub fn reaction_key(action: Action) -> &'static str {
    match action {
        Action::WaitPermission | Action::WaitPlan | Action::WaitQuestion => "waiting",
        Action::StuckCommand | Action::StuckQuiet => "stuck",
        other => action_key(other),
    }
}

/// How the tests of one session have gone so far.
#[derive(Default)]
struct SessionStory {
    /// Failures in a row so far.
    failures: u32,
    /// The streak length when the latest failure happened. Kept apart from `failures`
    /// because a report can be spoken after the tests have already passed again.
    last_streak: u32,
    /// Failures in a row before the most recent pass.
    recovered_after: u32,
}

pub struct Commentator {
    locale: Locale,
    /// Index last used from each line list, so the next pick differs.
    previous: HashMap<String, usize>,
    sessions: HashMap<String, SessionStory>,
}

impl Commentator {
    pub fn new(locale: Locale) -> Self {
        Self {
            locale,
            previous: HashMap::new(),
            sessions: HashMap::new(),
        }
    }

    pub fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
        self.previous.clear();
    }

    /// Record every event, including ones that are never spoken, to follow the story.
    pub fn observe(&mut self, category: Category, activity: &Activity) {
        if category == Category::Detail {
            return;
        }
        if self.sessions.len() > 256 {
            self.sessions.clear();
        }
        let story = self.sessions.entry(activity.session.clone()).or_default();
        match activity.action {
            Action::TestError => {
                story.failures += 1;
                story.last_streak = story.failures;
            }
            Action::TestOk => story.recovered_after = std::mem::take(&mut story.failures),
            _ => {}
        }
    }

    pub fn demo(&mut self) -> String {
        pick(&mut self.previous, "demo", &self.locale.talk.demo)
    }

    /// What the sidekick says when its subagents are done.
    pub fn sidekick_report(&mut self, report: Report) -> String {
        let talk = &self.locale.talk;
        let (name, lines) = match report.mood {
            Mood::Happy => ("sidekick_done", &talk.sidekick_done),
            Mood::Tired => ("sidekick_tired", &talk.sidekick_tired),
            Mood::Exhausted => ("sidekick_exhausted", &talk.sidekick_exhausted),
        };
        let number = spoken_number(report.jobs, &self.locale.meta.numbers);
        pick(&mut self.previous, name, lines).replace("{n}", &number)
    }

    pub fn describe(&mut self, category: Category, batch: &Batch) -> String {
        let Self {
            locale,
            previous,
            sessions,
        } = self;
        let activity = &batch.latest;
        let action = activity.action;
        let key = action_key(action);
        let who = if activity.sub {
            &locale.ui.subagent
        } else {
            &locale.ui.agent
        };
        let file = if activity.subject.is_empty() {
            locale.ui.unknown_file.clone()
        } else {
            locale.ui.file.replace(
                "{name}",
                &spoken_filename(&activity.subject, &locale.meta.dot),
            )
        };
        let story = sessions.get(&activity.session);
        let failures = story.map_or(0, |s| s.last_streak);
        let recovered = story.map_or(0, |s| s.recovered_after);
        let reads = batch.count(Action::Read);
        let repeats = batch.count(action);
        let Some(entry) = locale.actions.get(key) else {
            return String::new();
        };
        let numbers = locale.meta.numbers.as_str();
        let mut say = |name: &str, list: &[String], n: u32| {
            pick(previous, name, list).replace("{n}", &spoken_number(n, numbers))
        };

        let story_lines = &locale.story;
        let mut sentence = match action {
            Action::TestOk if recovered >= 1 => say(
                "test_ok_after_fail",
                &story_lines.test_ok_after_fail,
                recovered,
            ),
            Action::TestError if failures >= 2 => {
                say("test_fail_streak", &story_lines.test_fail_streak, failures)
            }
            Action::Read if category == Category::Progress && reads >= 2 => {
                say("reads", &story_lines.reads, reads)
            }
            _ => say(key, &entry.lines, 0),
        };
        if category == Category::Progress
            && reads >= 2
            && matches!(action, Action::Edit | Action::Test)
        {
            sentence = format!(
                "{}. {sentence}",
                say("reads_then", &story_lines.reads_then, reads)
            );
        }
        if category == Category::Error && action == Action::Error && repeats >= 2 {
            sentence = format!(
                "{sentence}. {}",
                say("error_repeat", &story_lines.error_repeat, repeats)
            );
        }
        let place = if activity.project.is_empty() {
            String::new()
        } else {
            locale.ui.place.replace(
                "{name}",
                &spoken_filename(&activity.project, &locale.meta.dot),
            )
        };
        let sentence = capitalize(
            &sentence
                .replace("{who}", who)
                .replace("{file}", &file)
                .replace("{where}", &place),
        );
        // Openers and quips are optional: a locale with empty lists reports plainly.
        let opener = say("openers", &locale.talk.openers, 0);
        let quip = say(&format!("{key}.quips"), &entry.quips, 0);
        [opener, format!("{sentence}."), quip]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Pick a random line, never the same one twice in a row from the same list.
fn pick(previous: &mut HashMap<String, usize>, name: &str, options: &[String]) -> String {
    if options.is_empty() {
        return String::new();
    }
    let mut index = fastrand::usize(..options.len());
    if options.len() > 1 && previous.get(name) == Some(&index) {
        index = (index + 1 + fastrand::usize(..options.len() - 1)) % options.len();
    }
    previous.insert(name.to_owned(), index);
    options[index].clone()
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// Make a file name speakable: `auth.ts` → `auth dot ts`, `user_profile` → `user profile`.
pub fn spoken_filename(name: &str, dot: &str) -> String {
    name.replace('.', &format!(" {dot} "))
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Numbers as the locale wants them spoken: digits, or Vietnamese words.
pub fn spoken_number(n: u32, style: &str) -> String {
    match style {
        "vi" => vietnamese_number(n),
        _ => n.to_string(),
    }
}

/// 21 → "hai mươi mốt", 105 → "một trăm linh năm".
fn vietnamese_number(n: u32) -> String {
    const DIGITS: [&str; 10] = [
        "không", "một", "hai", "ba", "bốn", "năm", "sáu", "bảy", "tám", "chín",
    ];
    if n >= 1000 {
        return n.to_string();
    }
    let (hundreds, tens, units) = (
        (n / 100) as usize,
        (n / 10 % 10) as usize,
        (n % 10) as usize,
    );
    let mut words = Vec::new();
    if hundreds > 0 {
        words.extend([DIGITS[hundreds], "trăm"]);
        if tens == 0 && units > 0 {
            words.push("linh");
        }
    }
    match tens {
        0 => {}
        1 => words.push("mười"),
        _ => words.extend([DIGITS[tens], "mươi"]),
    }
    match units {
        0 if n == 0 => words.push("không"),
        0 => {}
        1 if tens >= 2 => words.push("mốt"),
        5 if tens >= 1 => words.push("lăm"),
        _ => words.push(DIGITS[units]),
    }
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::locale::Locales;

    fn locale(code: &str) -> Locale {
        Locales::load(None).choose(code).clone()
    }

    fn batch(activities: &[Activity]) -> Batch {
        let mut announcer = crate::announcer::Announcer::new(60.0);
        for activity in activities {
            announcer.accept(Category::Progress, activity.clone(), 0.0);
        }
        announcer.next_report(0.0).unwrap().1
    }

    #[test]
    fn mentions_read_count_and_file_without_repeating_itself() {
        let read = Activity::new(Action::Read);
        let edit = Activity {
            subject: "auth.ts".into(),
            ..Activity::new(Action::Edit)
        };
        let report = batch(&[read.clone(), read, edit]);
        let mut commentator = Commentator::new(locale("vi"));
        let first = commentator.describe(Category::Progress, &report);
        assert!(first.contains("hai lượt"), "{first}");
        assert!(first.contains("tệp auth chấm ts"), "{first}");
        assert!(!first.contains('{'), "{first}");
        assert_ne!(first, commentator.describe(Category::Progress, &report));
    }

    #[test]
    fn english_uses_digits_and_its_own_file_words() {
        let read = Activity {
            subject: "main.rs".into(),
            ..Activity::new(Action::Read)
        };
        let mut commentator = Commentator::new(locale("en"));
        let text = commentator.describe(
            Category::Progress,
            &batch(&[read.clone(), read.clone(), read]),
        );
        assert!(
            text.contains(" 3 ") && text.contains("main dot rs"),
            "{text}"
        );
    }

    #[test]
    fn english_reports_plainly_without_opener_or_quip() {
        let mut commentator = Commentator::new(locale("en"));
        let text = commentator.describe(
            Category::Progress,
            &batch(&[Activity::new(Action::TestOk)]),
        );
        assert!(
            ["The tests passed.", "All tests passed."].contains(&text.as_str()),
            "{text}"
        );
    }

    #[test]
    fn tells_the_story_of_failing_then_passing_tests() {
        let mut commentator = Commentator::new(locale("vi"));
        for _ in 0..3 {
            commentator.observe(Category::Error, &Activity::new(Action::TestError));
        }
        commentator.observe(Category::Progress, &Activity::new(Action::TestOk));
        let text =
            commentator.describe(Category::Progress, &batch(&[Activity::new(Action::TestOk)]));
        assert!(text.contains("ba lần"), "{text}");
        // The failure report may be spoken after the pass; it still knows the streak.
        let mut errors = crate::announcer::Announcer::new(60.0);
        errors.accept(Category::Error, Activity::new(Action::TestError), 0.0);
        let text = commentator.describe(Category::Error, &errors.next_report(0.0).unwrap().1);
        assert!(text.contains("ba lần") || text.contains("thứ ba"), "{text}");
    }

    #[test]
    fn subagent_work_is_credited_to_the_sidekick() {
        let mut commentator = Commentator::new(locale("vi"));
        let web = Activity {
            sub: true,
            ..Activity::new(Action::Web)
        };
        let text = commentator.describe(Category::Progress, &batch(&[web]));
        assert!(text.contains("Đàn em của nó"), "{text}");
    }

    #[test]
    fn the_sidekick_reports_in_its_mood() {
        let mut commentator = Commentator::new(locale("vi"));
        let tired = commentator.sidekick_report(Report {
            mood: Mood::Exhausted,
            jobs: 7,
        });
        assert!(
            Locales::load(None)
                .choose("vi")
                .talk
                .sidekick_exhausted
                .iter()
                .any(|line| tired == line.replace("{n}", "bảy")),
            "{tired}"
        );
    }

    #[test]
    fn names_the_project_only_when_given() {
        let mut commentator = Commentator::new(locale("en"));
        let mut attention = crate::announcer::Announcer::new(60.0);
        let wait = Activity {
            project: "agent-snitch".into(),
            ..Activity::new(Action::WaitPermission)
        };
        attention.accept(Category::Attention, wait, 0.0);
        let text =
            commentator.describe(Category::Attention, &attention.next_report(0.0).unwrap().1);
        assert!(text.contains("in agent snitch"), "{text}");
        assert!(!text.contains('{'), "{text}");
        attention.accept(
            Category::Attention,
            Activity::new(Action::StuckQuiet),
            100.0,
        );
        let text = commentator.describe(
            Category::Attention,
            &attention.next_report(100.0).unwrap().1,
        );
        assert!(
            !text.contains("agent snitch") && !text.contains('{'),
            "{text}"
        );
    }

    #[test]
    fn speaks_vietnamese_numbers() {
        let cases = [
            (0, "không"),
            (1, "một"),
            (10, "mười"),
            (15, "mười lăm"),
            (21, "hai mươi mốt"),
            (34, "ba mươi bốn"),
            (105, "một trăm linh năm"),
            (110, "một trăm mười"),
        ];
        for (n, words) in cases {
            assert_eq!(spoken_number(n, "vi"), words);
        }
        assert_eq!(spoken_number(21, "digits"), "21");
    }
}
