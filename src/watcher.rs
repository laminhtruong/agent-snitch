//! Scans `~/.claude/projects` for transcripts that grew.
//!
//! Polls file sizes twice a second instead of subscribing to file-system events:
//! a few hundred `stat` calls cost next to nothing and never miss a change.

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::transcript::{Activity, Category, Transcript};

pub struct Watcher {
    root: PathBuf,
    started: SystemTime,
    transcripts: HashMap<PathBuf, Transcript>,
}

impl Watcher {
    /// Remember where every existing transcript ends, so old news is never told.
    pub fn new(root: PathBuf) -> Self {
        let mut watcher = Self {
            root,
            started: SystemTime::now(),
            transcripts: HashMap::new(),
        };
        for path in watcher.files() {
            if let Ok(mut file) = File::open(&path)
                && let Ok(transcript) = Transcript::at_end(&mut file)
            {
                watcher.transcripts.insert(path, transcript);
            }
        }
        watcher
    }

    pub fn poll(&mut self) -> Vec<(Category, Activity)> {
        let mut events = Vec::new();
        let files = self.files();
        for path in &files {
            let Ok(info) = path.metadata() else { continue };
            if self
                .transcripts
                .get(path)
                .is_some_and(|t| t.offset() == info.len())
            {
                continue;
            }
            let Ok(mut file) = File::open(path) else {
                continue;
            };
            let transcript = match self.transcripts.entry(path.clone()) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    // Files created after start-up are read from the top; older ones skip their history.
                    let fresh = info.modified().is_ok_and(|time| time >= self.started);
                    let transcript = if fresh {
                        Transcript::from_start()
                    } else {
                        match Transcript::at_end(&mut file) {
                            Ok(transcript) => transcript,
                            Err(_) => continue,
                        }
                    };
                    entry.insert(transcript)
                }
            };
            if let Ok(found) = transcript.read(&mut file) {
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
        for project in subdirectories(&self.root) {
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

        let mut watcher = Watcher::new(root.clone());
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
        std::fs::remove_dir_all(root).ok();
    }
}
