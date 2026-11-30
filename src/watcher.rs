//! Scans `~/.claude/projects` (and any extra Claude folders) for transcripts that grew.
//!
//! Polls file sizes twice a second instead of subscribing to file-system events:
//! a few hundred `stat` calls cost next to nothing and never miss a change.

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::transcript::{Activity, Category, Transcript};

/// A subagent whose transcript is quiet this long has probably finished.
const SUBAGENT_QUIET: Duration = Duration::from_secs(15);
/// A session silent this long no longer counts its unanswered subagents as working.
const SESSION_GONE: Duration = Duration::from_secs(15 * 60);

pub struct Watcher {
    roots: Vec<PathBuf>,
    started: SystemTime,
    transcripts: HashMap<PathBuf, Followed>,
}

struct Followed {
    transcript: Transcript,
    /// Session the file belongs to (subagent files count for their parent session).
    session: String,
    /// When the file last grew.
    grew: SystemTime,
    /// A subagent's own transcript.
    sub: bool,
}

/// What a session's transcripts show about it.
#[derive(Clone, Copy, Debug)]
pub struct Liveliness {
    pub last_write: SystemTime,
    pub command_running: bool,
}

impl Watcher {
    /// Remember where every existing transcript ends, so old news is never told.
    pub fn new(roots: Vec<PathBuf>) -> Self {
        let mut watcher = Self {
            roots,
            started: SystemTime::now(),
            transcripts: HashMap::new(),
        };
        for path in watcher.files() {
            if let Ok(mut file) = File::open(&path)
                && let Ok(transcript) = Transcript::at_end(&mut file)
            {
                let grew = modified(&path).unwrap_or(watcher.started);
                watcher
                    .transcripts
                    .insert(path.clone(), Followed::new(transcript, &path, grew));
            }
        }
        watcher
    }

    /// The latest write and running commands across a session's transcripts.
    pub fn liveliness(&self, session: &str) -> Option<Liveliness> {
        self.transcripts
            .values()
            .filter(|f| f.session == session)
            .fold(None, |found: Option<Liveliness>, f| {
                let mut live = found.unwrap_or(Liveliness {
                    last_write: f.grew,
                    command_running: false,
                });
                live.last_write = live.last_write.max(f.grew);
                live.command_running |= f.transcript.command_running();
                Some(live)
            })
    }

    /// Whether a subagent is at work: one was started and has not returned (in a session
    /// that is still writing), or a subagent's transcript grew lately or runs a command.
    pub fn subagents_busy(&self, now: SystemTime) -> bool {
        let within = |time: SystemTime, limit: Duration| {
            now.duration_since(time).unwrap_or_default() <= limit
        };
        self.transcripts.values().any(|f| {
            if f.sub {
                within(f.grew, SUBAGENT_QUIET)
                    || (f.transcript.command_running() && within(f.grew, SESSION_GONE))
            } else {
                f.transcript.agent_running()
                    && self
                        .liveliness(&f.session)
                        .is_some_and(|live| within(live.last_write, SESSION_GONE))
            }
        })
    }

    pub fn poll(&mut self) -> Vec<(Category, Activity)> {
        let mut events = Vec::new();
        let files = self.files();
        for path in &files {
            let Ok(info) = path.metadata() else { continue };
            if self
                .transcripts
                .get(path)
                .is_some_and(|f| f.transcript.offset() == info.len())
            {
                continue;
            }
            let Ok(mut file) = File::open(path) else {
                continue;
            };
            let followed = match self.transcripts.entry(path.clone()) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    // Files created after start-up are read from the top; older ones skip their
                    // history. File times can be coarse, so allow a little slack.
                    let fresh = info
                        .modified()
                        .is_ok_and(|time| time + Duration::from_secs(2) >= self.started);
                    let transcript = if fresh {
                        Transcript::from_start()
                    } else {
                        match Transcript::at_end(&mut file) {
                            Ok(transcript) => transcript,
                            Err(_) => continue,
                        }
                    };
                    entry.insert(Followed::new(transcript, path, self.started))
                }
            };
            followed.grew = SystemTime::now();
            if let Ok(found) = followed.transcript.read(&mut file) {
                events.extend(found);
            }
        }
        if self.transcripts.len() > files.len() {
            self.transcripts.retain(|path, _| files.contains(path));
        }
        events
    }

    /// `<project>/<session>.jsonl` and `<project>/<session>/subagents/<agent>.jsonl`.
    fn files(&self) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for project in self.roots.iter().flat_map(|root| subdirectories(root)) {
            for entry in entries(&project) {
                if entry.extension().is_some_and(|ext| ext == "jsonl") {
                    found.push(entry);
                } else if entry.is_dir() {
                    found.extend(
                        entries(&entry.join("subagents"))
                            .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl")),
                    );
                }
            }
        }
        found
    }
}

impl Followed {
    fn new(transcript: Transcript, path: &Path, grew: SystemTime) -> Self {
        Self {
            transcript,
            session: session_of(path),
            grew,
            sub: in_subagents(path),
        }
    }
}

/// `<project>/<session>.jsonl` → session; `<project>/<session>/subagents/<agent>.jsonl` → session.
fn session_of(path: &Path) -> String {
    let named = if in_subagents(path) {
        path.parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
    } else {
        path.file_stem()
    };
    named
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn in_subagents(path: &Path) -> bool {
    path.parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name == "subagents")
}

fn modified(path: &Path) -> Option<SystemTime> {
    path.metadata().and_then(|m| m.modified()).ok()
}

fn entries(dir: &Path) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
}

fn subdirectories(dir: &Path) -> impl Iterator<Item = PathBuf> {
    entries(dir).filter(|path| path.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::Action;
    use std::io::Write;

    fn tool(id: &str, name: &str, sidechain: bool) -> String {
        format!(
            "{{\"type\":\"assistant\",\"isSidechain\":{sidechain},\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":\"{id}\",\"name\":\"{name}\",\"input\":{{}}}}]}}}}\n"
        )
    }

    #[test]
    fn ignores_history_then_reads_existing_new_and_subagent_files() {
        let root = std::env::temp_dir().join(format!("agent-snitch-test-{}", std::process::id()));
        let project = root.join("project");
        std::fs::create_dir_all(project.join("session").join("subagents")).unwrap();
        let existing = project.join("existing.jsonl");
        std::fs::write(&existing, tool("old", "Grep", false)).unwrap();

        let mut watcher = Watcher::new(vec![root.clone()]);
        assert!(watcher.poll().is_empty());

        std::fs::OpenOptions::new()
            .append(true)
            .open(&existing)
            .unwrap()
            .write_all(tool("new", "Edit", false).as_bytes())
            .unwrap();
        std::fs::write(project.join("fresh.jsonl"), tool("t", "Read", false)).unwrap();
        std::fs::write(
            project
                .join("session")
                .join("subagents")
                .join("agent-1.jsonl"),
            tool("s", "Glob", true),
        )
        .unwrap();

        let mut found: Vec<(Action, bool)> = watcher
            .poll()
            .into_iter()
            .filter(|(category, _)| *category == Category::Progress)
            .map(|(_, activity)| (activity.action, activity.sub))
            .collect();
        found.sort_by_key(|(action, _)| format!("{action:?}"));
        assert_eq!(
            found,
            [
                (Action::Edit, false),
                (Action::Read, false),
                (Action::Search, true)
            ]
        );
        assert!(watcher.poll().is_empty());
        assert!(watcher.liveliness("session").is_some());
        assert!(watcher.liveliness("fresh").is_some());
        assert!(watcher.liveliness("nobody").is_none());

        // The subagent just wrote, so it counts as busy until it has been quiet a while.
        let now = SystemTime::now();
        assert!(watcher.subagents_busy(now));
        assert!(!watcher.subagents_busy(now + Duration::from_secs(60)));
        std::fs::remove_dir_all(root).ok();
    }
}
