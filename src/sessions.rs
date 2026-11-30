//! Watches `~/.claude/sessions/<pid>.json`, where every running Claude Code session
//! records whether it is busy, idle or waiting for the user, and turns that into
//! "the agent needs you" and "the agent seems stuck" reports.
//!
//! The file format is internal to Claude Code, so every field is optional and a file
//! that cannot be read is skipped. Fields used: `sessionId`, `pid`, `cwd`, `status`
//! (`busy`, `idle`, `waiting`) and `waitingFor` (e.g. `approve Bash: …`, `approve plan`,
//! `input needed`, `dialog open`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

use crate::config::Attention;
use crate::transcript::{Action, Activity};
use crate::watcher::Liveliness;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub id: String,
    pub pid: u32,
    pub project: String,
    pub status: String,
    pub waiting_for: String,
}

impl Session {
    pub fn parse(json: &[u8]) -> Option<Self> {
        let value: Value = serde_json::from_slice(json).ok()?;
        let text = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let id = text("sessionId");
        if id.is_empty() {
            return None;
        }
        let cwd = text("cwd");
        Some(Self {
            id,
            pid: value.get("pid").and_then(Value::as_u64).unwrap_or(0) as u32,
            project: cwd
                .rsplit(['/', '\\'])
                .find(|part| !part.is_empty())
                .unwrap_or_default()
                .to_owned(),
            status: text("status"),
            waiting_for: text("waitingFor"),
        })
    }

    /// What the user is being asked for, when the session waits.
    fn wait(&self) -> Option<Action> {
        if self.status != "waiting" {
            return None;
        }
        let what = self.waiting_for.to_ascii_lowercase();
        Some(if what.starts_with("approve plan") {
            Action::WaitPlan
        } else if what.starts_with("approve") || what.contains("permission") {
            Action::WaitPermission
        } else {
            Action::WaitQuestion
        })
    }
}

/// What has been said about one session.
struct Track {
    session: Session,
    /// When the current status (and wait reason) started.
    since: f64,
    /// Reports given for the current wait: 0, 1 (told), 2 (reminded).
    told: u8,
    /// Last write seen when a stuck report was given, so each quiet stretch is told once.
    stuck_told: Option<SystemTime>,
}

pub struct Monitor {
    dirs: Vec<PathBuf>,
    tracks: HashMap<String, Track>,
    next_scan: f64,
}

impl Monitor {
    pub fn new(dirs: Vec<PathBuf>) -> Self {
        Self {
            dirs,
            tracks: HashMap::new(),
            next_scan: 0.0,
        }
    }

    /// Read the session files (once a second) and return what deserves a report.
    pub fn poll(
        &mut self,
        now: f64,
        rules: &Attention,
        liveliness: impl Fn(&str) -> Option<Liveliness>,
    ) -> Vec<Activity> {
        if now < self.next_scan {
            return Vec::new();
        }
        self.next_scan = now + 1.0;
        let sessions: Vec<Session> = self
            .dirs
            .iter()
            .flat_map(|dir| read_sessions(dir))
            .filter(|s| is_running(s.pid))
            .collect();
        self.update(sessions, now, SystemTime::now(), rules, liveliness)
    }

    fn update(
        &mut self,
        sessions: Vec<Session>,
        now: f64,
        wall: SystemTime,
        rules: &Attention,
        liveliness: impl Fn(&str) -> Option<Liveliness>,
    ) -> Vec<Activity> {
        let several = sessions.len() > 1;
        self.tracks
            .retain(|id, _| sessions.iter().any(|s| &s.id == id));
        let mut reports = Vec::new();
        for session in sessions {
            let track = self
                .tracks
                .entry(session.id.clone())
                .or_insert_with(|| Track {
                    session: session.clone(),
                    since: now,
                    told: 0,
                    stuck_told: None,
                });
            if track.session.status != session.status
                || track.session.waiting_for != session.waiting_for
            {
                track.since = now;
                track.told = 0;
            }
            track.session = session;
            let session = &track.session;
            let report = |action| Activity {
                session: session.id.clone(),
                project: if several {
                    session.project.clone()
                } else {
                    String::new()
                },
                ..Activity::new(action)
            };
            let waited = now - track.since;

            if let Some(action) = session.wait() {
                let due = match track.told {
                    0 => rules.delay_seconds as f64,
                    1 if rules.remind_seconds > 0 => rules.remind_seconds as f64,
                    _ => f64::INFINITY,
                };
                if waited >= due {
                    track.told += 1;
                    reports.push(report(action));
                }
            } else if session.status == "busy"
                && let Some(live) = liveliness(&session.id)
            {
                let quiet = wall
                    .duration_since(live.last_write)
                    .map_or(0.0, |d| d.as_secs_f64())
                    .min(waited);
                let (limit, action) = if live.command_running {
                    (rules.long_command_seconds, Action::StuckCommand)
                } else {
                    (rules.quiet_seconds, Action::StuckQuiet)
                };
                if limit > 0 && quiet >= limit as f64 && track.stuck_told != Some(live.last_write) {
                    track.stuck_told = Some(live.last_write);
                    reports.push(report(action));
                }
            }
        }
        reports
    }
}

fn read_sessions(dir: &Path) -> Vec<Session> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| std::fs::read(path).ok())
        .filter_map(|bytes| Session::parse(&bytes))
        .collect()
}

/// A session file outlives a crashed Claude Code; only trust files of live processes.
fn is_running(pid: u32) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        if pid == 0 {
            return true;
        }
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return false;
            }
            let mut code = 0u32;
            let alive = GetExitCodeProcess(process, &mut code) != 0 && code == STILL_ACTIVE as u32;
            CloseHandle(process);
            alive
        }
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn session(id: &str, status: &str, waiting_for: &str) -> Session {
        Session {
            id: id.into(),
            pid: 1,
            project: format!("proj-{id}"),
            status: status.into(),
            waiting_for: waiting_for.into(),
        }
    }

    fn rules() -> Attention {
        Attention::default()
    }

    #[test]
    fn parses_a_session_file() {
        let json = br#"{"pid":1772,"sessionId":"abc","cwd":"E:\\vibe\\agent-snitch","status":"waiting","waitingFor":"approve Bash: cargo test"}"#;
        let parsed = Session::parse(json).unwrap();
        assert_eq!(parsed.project, "agent-snitch");
        assert_eq!(parsed.wait(), Some(Action::WaitPermission));
        assert_eq!(
            session("a", "waiting", "approve plan").wait(),
            Some(Action::WaitPlan)
        );
        assert_eq!(
            session("a", "waiting", "input needed").wait(),
            Some(Action::WaitQuestion)
        );
        assert_eq!(session("a", "busy", "").wait(), None);
        assert!(Session::parse(b"{}").is_none());
    }

    #[test]
    fn tells_a_wait_after_the_delay_then_reminds_once() {
        let mut monitor = Monitor::new(vec![]);
        let wall = SystemTime::now();
        let none = |_: &str| None;
        let waiting = || vec![session("a", "waiting", "approve Bash: ls")];
        assert!(
            monitor
                .update(waiting(), 0.0, wall, &rules(), none)
                .is_empty()
        );
        assert!(
            monitor
                .update(waiting(), 5.0, wall, &rules(), none)
                .is_empty()
        );
        let told = monitor.update(waiting(), 6.0, wall, &rules(), none);
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].action, Action::WaitPermission);
        assert_eq!(told[0].project, "", "one session: no need to name it");
        assert!(
            monitor
                .update(waiting(), 60.0, wall, &rules(), none)
                .is_empty()
        );
        assert_eq!(
            monitor.update(waiting(), 120.0, wall, &rules(), none).len(),
            1
        );
        assert!(
            monitor
                .update(waiting(), 999.0, wall, &rules(), none)
                .is_empty()
        );
        // Answered, then a new question: told again.
        monitor.update(vec![session("a", "busy", "")], 1000.0, wall, &rules(), none);
        monitor.update(waiting(), 1001.0, wall, &rules(), none);
        assert_eq!(
            monitor
                .update(waiting(), 1007.0, wall, &rules(), none)
                .len(),
            1
        );
    }

    #[test]
    fn a_quick_answer_is_never_told() {
        let mut monitor = Monitor::new(vec![]);
        let wall = SystemTime::now();
        let none = |_: &str| None;
        monitor.update(
            vec![session("a", "waiting", "approve plan")],
            0.0,
            wall,
            &rules(),
            none,
        );
        monitor.update(vec![session("a", "busy", "")], 3.0, wall, &rules(), none);
        assert!(
            monitor
                .update(vec![session("a", "busy", "")], 30.0, wall, &rules(), none)
                .is_empty()
        );
    }

    #[test]
    fn names_the_project_when_several_sessions_run() {
        let mut monitor = Monitor::new(vec![]);
        let wall = SystemTime::now();
        let none = |_: &str| None;
        let both = || {
            vec![
                session("a", "waiting", "input needed"),
                session("b", "idle", ""),
            ]
        };
        monitor.update(both(), 0.0, wall, &rules(), none);
        let told = monitor.update(both(), 10.0, wall, &rules(), none);
        assert_eq!(told[0].project, "proj-a");
    }

    #[test]
    fn stuck_reports_once_per_quiet_stretch() {
        let mut monitor = Monitor::new(vec![]);
        let start = SystemTime::now();
        let busy = || vec![session("a", "busy", "")];
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let quiet = |running: bool| {
            move |_: &str| {
                Some(Liveliness {
                    last_write: start,
                    command_running: running,
                })
            }
        };
        monitor.update(busy(), 0.0, at(0), &rules(), quiet(true));
        assert!(
            monitor
                .update(busy(), 80.0, at(80), &rules(), quiet(true))
                .is_empty()
        );
        let told = monitor.update(busy(), 90.0, at(90), &rules(), quiet(true));
        assert_eq!(told[0].action, Action::StuckCommand);
        assert!(
            monitor
                .update(busy(), 400.0, at(400), &rules(), quiet(false))
                .is_empty()
        );

        // A different quiet stretch without a command: told after the quiet limit.
        let later = at(500);
        let quiet_since_later = |_: &str| {
            Some(Liveliness {
                last_write: later,
                command_running: false,
            })
        };
        assert!(
            monitor
                .update(busy(), 600.0, at(600), &rules(), quiet_since_later)
                .is_empty()
        );
        let told = monitor.update(busy(), 680.0, at(680), &rules(), quiet_since_later);
        assert_eq!(told[0].action, Action::StuckQuiet);
    }
}
