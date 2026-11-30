//! Reads what Claude Code newly appended to its JSONL transcripts and turns it into events.
//!
//! The transcript format is internal to Claude Code and undocumented, so every field is
//! treated as optional: use it if present, skip the record otherwise.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Seek, SeekFrom};

use serde_json::Value;

/// What the agent just did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Read,
    Search,
    Edit,
    Shell,
    Test,
    TestOk,
    TestError,
    Error,
    Web,
    Spawn,
    Done,
    /// Waiting for the user to allow a tool.
    WaitPermission,
    /// Waiting for the user to approve a plan.
    WaitPlan,
    /// Waiting for the user to answer a question or a dialog.
    WaitQuestion,
    /// A command has been running for a long time.
    StuckCommand,
    /// Working, but nothing written for a long time.
    StuckQuiet,
}

/// Kind of report; each has its own on/off switch in the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    /// The agent needs the user, or seems stuck.
    Attention,
    Progress,
    Error,
    Detail,
    Done,
}

impl Category {
    pub const ALL: [Category; 5] = [
        Category::Attention,
        Category::Progress,
        Category::Error,
        Category::Detail,
        Category::Done,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Category::Attention => "attention",
            Category::Progress => "progress",
            Category::Error => "error",
            Category::Detail => "detail",
            Category::Done => "done",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activity {
    pub action: Action,
    /// Bare file name (e.g. `auth.ts`), or empty.
    pub subject: String,
    pub session: String,
    /// Done by a subagent ("sidekick") rather than the main agent.
    pub sub: bool,
    /// Project folder name, set when several sessions are open so it is worth saying.
    pub project: String,
}

impl Activity {
    pub fn new(action: Action) -> Self {
        Self {
            action,
            subject: String::new(),
            session: String::new(),
            sub: false,
            project: String::new(),
        }
    }
}

/// Lines longer than this (usually huge tool output) are skipped.
const MAX_LINE: usize = 8 * 1024 * 1024;
/// Read at most this much per poll so a huge backlog cannot stall the app.
const MAX_READ: u64 = 16 * 1024 * 1024;
const MEMORY: usize = 4096;

/// A size-capped map that forgets its oldest entries.
struct Recent<K: std::hash::Hash + Eq + Clone, V = ()> {
    map: HashMap<K, V>,
    order: VecDeque<K>,
}

impl<K: std::hash::Hash + Eq + Clone, V> Default for Recent<K, V> {
    fn default() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
        }
    }
}

impl<K: std::hash::Hash + Eq + Clone, V> Recent<K, V> {
    fn insert(&mut self, key: K, value: V) -> bool {
        if self.map.contains_key(&key) {
            return false;
        }
        self.map.insert(key.clone(), value);
        self.order.push_back(key);
        if self.order.len() > MEMORY
            && let Some(old) = self.order.pop_front()
        {
            self.map.remove(&old);
        }
        true
    }

    fn get(&self, key: &K) -> Option<&V> {
        self.map.get(key)
    }
}

/// Read position and memory for one transcript file.
pub struct Transcript {
    offset: u64,
    /// Skipping the rest of an oversized line, or of a partial line written before start-up.
    discard: bool,
    seen: Recent<(u8, String)>,
    tools: Recent<String, Action>,
    /// Shell commands started and not finished yet.
    running: HashMap<String, ()>,
    /// Subagents started and not finished yet.
    agents: HashMap<String, ()>,
}

impl Transcript {
    pub fn from_start() -> Self {
        Self {
            offset: 0,
            discard: false,
            seen: Recent::default(),
            tools: Recent::default(),
            running: HashMap::new(),
            agents: HashMap::new(),
        }
    }

    /// Start at the end of the file, ignoring history from before the app started.
    pub fn at_end<S: Read + Seek>(stream: &mut S) -> std::io::Result<Self> {
        let end = stream.seek(SeekFrom::End(0))?;
        let mut discard = false;
        if end > 0 {
            stream.seek(SeekFrom::End(-1))?;
            let mut last = [0u8];
            stream.read_exact(&mut last)?;
            discard = last[0] != b'\n';
        }
        Ok(Self {
            offset: end,
            discard,
            ..Self::from_start()
        })
    }

    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// A shell command was started and its result has not been written yet.
    pub fn command_running(&self) -> bool {
        !self.running.is_empty()
    }

    /// A subagent was started and has not returned yet.
    pub fn agent_running(&self) -> bool {
        !self.agents.is_empty()
    }

    /// Read newly completed lines and return events not reported before.
    pub fn read<S: Read + Seek>(
        &mut self,
        stream: &mut S,
    ) -> std::io::Result<Vec<(Category, Activity)>> {
        let end = stream.seek(SeekFrom::End(0))?;
        if end < self.offset {
            // The file was truncated or replaced: start over.
            self.offset = 0;
            self.discard = false;
        }
        stream.seek(SeekFrom::Start(self.offset))?;
        let mut buffer = Vec::new();
        stream.take(MAX_READ).read_to_end(&mut buffer)?;

        let mut events = Vec::new();
        let mut start = 0;
        while let Some(length) = buffer[start..].iter().position(|&b| b == b'\n') {
            let line = &buffer[start..start + length];
            start += length + 1;
            if std::mem::take(&mut self.discard) || line.len() > MAX_LINE {
                continue;
            }
            if let Ok(record) = serde_json::from_slice::<Value>(line) {
                self.collect(&record, &mut events);
            }
        }
        let rest = buffer.len() - start;
        if rest > MAX_LINE {
            // An oversized partial line: drop it, and keep dropping until its newline.
            start = buffer.len();
            self.discard = true;
        }
        self.offset += start as u64;
        Ok(events)
    }

    fn collect(&mut self, record: &Value, events: &mut Vec<(Category, Activity)>) {
        self.follow_commands(record);
        for (key, category, activity) in parse_record(record, &mut self.tools) {
            if self.seen.insert(key, ()) {
                events.push((category, activity));
            }
        }
    }
}

impl Transcript {
    /// Track shell commands and subagents that have started but not finished.
    fn follow_commands(&mut self, record: &Value) {
        let Some(content) = record.pointer("/message/content").and_then(Value::as_array) else {
            return;
        };
        for block in content {
            let id = |key| block.get(key).and_then(Value::as_str).map(str::to_owned);
            match block.get("type").and_then(Value::as_str) {
                Some("tool_use") => {
                    let open = match block.get("name").and_then(Value::as_str) {
                        Some("Bash" | "PowerShell") => &mut self.running,
                        Some("Agent" | "Task") => &mut self.agents,
                        _ => continue,
                    };
                    if let Some(id) = id("id")
                        && open.len() < 64
                    {
                        open.insert(id, ());
                    }
                }
                Some("tool_result") => {
                    if let Some(id) = id("tool_use_id") {
                        self.running.remove(&id);
                        self.agents.remove(&id);
                    }
                }
                _ => {}
            }
        }
    }
}

type Keyed = ((u8, String), Category, Activity);

fn parse_record(record: &Value, tools: &mut Recent<String, Action>) -> Vec<Keyed> {
    let mut out = Vec::new();
    let kind = record
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if kind != "assistant" && kind != "user" {
        return out;
    }
    let Some(message) = record.get("message") else {
        return out;
    };
    let Some(content) = message.get("content").and_then(Value::as_array) else {
        return out;
    };
    let session = record
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let sub = record
        .get("isSidechain")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let activity = |action, subject: String| Activity {
        action,
        subject,
        session: session.to_owned(),
        sub,
        project: String::new(),
    };

    for block in content {
        match block.get("type").and_then(Value::as_str) {
            Some("tool_use") => {
                let (Some(id), Some(name)) = (
                    block.get("id").and_then(Value::as_str),
                    block.get("name").and_then(Value::as_str),
                ) else {
                    continue;
                };
                let input = block.get("input").unwrap_or(&Value::Null);
                let Some(action) = classify_tool(name, input) else {
                    continue;
                };
                let subject = match action {
                    Action::Read | Action::Edit => file_name(
                        input
                            .get("file_path")
                            .or_else(|| input.get("notebook_path"))
                            .and_then(Value::as_str),
                    ),
                    _ => String::new(),
                };
                tools.insert(id.to_owned(), action);
                let event = activity(action, subject);
                out.push(((0, id.to_owned()), Category::Progress, event.clone()));
                out.push(((1, id.to_owned()), Category::Detail, event));
            }
            Some("tool_result") => {
                let Some(id) = block.get("tool_use_id").and_then(Value::as_str) else {
                    continue;
                };
                let is_test = tools.get(&id.to_owned()) == Some(&Action::Test);
                match block.get("is_error").and_then(Value::as_bool) {
                    Some(true) => {
                        let action = if is_test {
                            Action::TestError
                        } else {
                            Action::Error
                        };
                        out.push((
                            (2, id.to_owned()),
                            Category::Error,
                            activity(action, String::new()),
                        ));
                    }
                    _ if is_test => {
                        out.push((
                            (3, id.to_owned()),
                            Category::Progress,
                            activity(Action::TestOk, String::new()),
                        ));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    let end_turn = message.get("stop_reason").and_then(Value::as_str) == Some("end_turn");
    if kind == "assistant" && end_turn && !sub {
        let id = message
            .get("id")
            .or_else(|| record.get("uuid"))
            .and_then(Value::as_str);
        if let Some(id) = id {
            out.push((
                (4, id.to_owned()),
                Category::Done,
                activity(Action::Done, String::new()),
            ));
        }
    }
    out
}

fn classify_tool(name: &str, input: &Value) -> Option<Action> {
    Some(match name {
        "Read" => Action::Read,
        "Glob" | "Grep" => Action::Search,
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => Action::Edit,
        "Bash" | "PowerShell" => {
            let command = input
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if is_test_command(command) {
                Action::Test
            } else {
                Action::Shell
            }
        }
        "WebFetch" | "WebSearch" => Action::Web,
        "Agent" | "Task" => Action::Spawn,
        _ if name.starts_with("mcp__")
            && ["browser", "playwright", "chrome"]
                .iter()
                .any(|word| name.contains(word)) =>
        {
            Action::Web
        }
        _ => return None,
    })
}

/// Whether a shell command runs a test suite, also after `cd x &&` or inside a chain.
pub fn is_test_command(command: &str) -> bool {
    command.split(['&', ';', '|', '\n']).any(|segment| {
        let words: Vec<&str> = segment.split_whitespace().collect();
        let mut words = words.as_slice();
        if let ["npx" | "uvx" | "bunx" | "pnpx", rest @ ..] = words {
            words = rest;
        }
        if let [
            "python" | "python3" | "py" | "uv" | "poetry",
            "-m" | "run",
            rest @ ..,
        ] = words
        {
            words = rest;
        }
        matches!(
            words,
            ["npm" | "pnpm" | "yarn" | "bun", "test" | "t", ..]
                | [
                    "npm" | "pnpm" | "yarn" | "bun",
                    "run",
                    "test" | "test:unit" | "test:e2e",
                    ..
                ]
                | ["pytest" | "vitest" | "jest" | "ctest" | "phpunit", ..]
                | ["cargo", "test" | "nextest", ..]
                | [
                    "go" | "dotnet" | "deno" | "swift" | "flutter" | "mix",
                    "test",
                    ..
                ]
                | ["unittest", ..]
                | ["gradle" | "./gradlew" | "gradlew" | "mvn", "test", ..]
        )
    })
}

/// The last path component, if it is short enough to be worth saying out loud.
pub fn file_name(path: Option<&str>) -> String {
    let Some(path) = path else {
        return String::new();
    };
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    if name.is_empty() || name.starts_with('.') || name.chars().count() > 48 {
        return String::new();
    }
    name.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Cursor;

    fn line(value: Value) -> Vec<u8> {
        let mut bytes = serde_json::to_vec(&value).unwrap();
        bytes.push(b'\n');
        bytes
    }

    fn tool(id: &str, name: &str, input: Value) -> Vec<u8> {
        line(json!({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": id, "name": name, "input": input}
        ]}}))
    }

    fn result(id: &str, error: Option<bool>) -> Vec<u8> {
        let mut block = json!({"type": "tool_result", "tool_use_id": id});
        if let Some(error) = error {
            block["is_error"] = json!(error);
        }
        line(json!({"type": "user", "message": {"content": [block]}}))
    }

    fn actions(events: &[(Category, Activity)]) -> Vec<(Category, Action)> {
        events.iter().map(|(c, a)| (*c, a.action)).collect()
    }

    #[test]
    fn skips_history_and_partial_line_present_at_start() {
        let mut stream = Cursor::new(tool("old", "Grep", json!({})));
        let partial = tool("half", "Read", json!({}));
        stream.get_mut().extend_from_slice(&partial[..10]);
        let mut transcript = Transcript::at_end(&mut stream).unwrap();
        stream.get_mut().extend_from_slice(&partial[10..]);
        stream.get_mut().extend(tool(
            "new",
            "Edit",
            json!({"file_path": "C:\\src\\auth.ts"}),
        ));
        let events = transcript.read(&mut stream).unwrap();
        assert_eq!(
            actions(&events),
            [
                (Category::Progress, Action::Edit),
                (Category::Detail, Action::Edit)
            ]
        );
        assert_eq!(events[0].1.subject, "auth.ts");
    }

    #[test]
    fn waits_for_split_line_and_ignores_repeats() {
        let mut stream = Cursor::new(Vec::new());
        let record = tool("call", "Read", json!({"file_path": "đăng nhập.ts"}));
        stream
            .get_mut()
            .extend_from_slice(&record[..record.len() - 1]);
        let mut transcript = Transcript::from_start();
        assert!(transcript.read(&mut stream).unwrap().is_empty());

        let done = line(json!({"type": "assistant", "message": {
            "id": "m1", "stop_reason": "end_turn", "content": [{"type": "text", "text": "done"}]}}));
        for chunk in [
            &b"\n"[..],
            &record,
            &result("call", Some(true)),
            &result("call", Some(true)),
            &done,
            &done,
        ] {
            stream.get_mut().extend_from_slice(chunk);
        }
        let events = transcript.read(&mut stream).unwrap();
        assert_eq!(
            actions(&events),
            [
                (Category::Progress, Action::Read),
                (Category::Detail, Action::Read),
                (Category::Error, Action::Error),
                (Category::Done, Action::Done),
            ]
        );
        assert_eq!(events[0].1.subject, "đăng nhập.ts");
    }

    #[test]
    fn distinguishes_test_start_failure_and_pass() {
        let mut bytes = tool("fail", "Bash", json!({"command": "cd web && npm test"}));
        bytes.extend(result("fail", Some(true)));
        bytes.extend(tool(
            "pass",
            "PowerShell",
            json!({"command": "cargo test --release"}),
        ));
        bytes.extend(result("pass", None));
        let events = Transcript::from_start()
            .read(&mut Cursor::new(bytes))
            .unwrap();
        assert_eq!(
            actions(&events),
            [
                (Category::Progress, Action::Test),
                (Category::Detail, Action::Test),
                (Category::Error, Action::TestError),
                (Category::Progress, Action::Test),
                (Category::Detail, Action::Test),
                (Category::Progress, Action::TestOk),
            ]
        );
    }

    #[test]
    fn marks_subagent_work_and_skips_its_end_turn() {
        let bytes = line(
            json!({"type": "assistant", "isSidechain": true, "message": {
            "id": "s1", "stop_reason": "end_turn",
            "content": [{"type": "tool_use", "id": "w", "name": "WebFetch", "input": {}}]}}),
        );
        let events = Transcript::from_start()
            .read(&mut Cursor::new(bytes))
            .unwrap();
        assert_eq!(
            actions(&events),
            [
                (Category::Progress, Action::Web),
                (Category::Detail, Action::Web)
            ]
        );
        assert!(events[0].1.sub);
    }

    #[test]
    fn follows_running_commands_and_subagents() {
        let mut stream = Cursor::new(tool("a", "Agent", json!({})));
        stream
            .get_mut()
            .extend(tool("b", "Bash", json!({"command": "ls"})));
        let mut transcript = Transcript::from_start();
        transcript.read(&mut stream).unwrap();
        assert!(transcript.agent_running() && transcript.command_running());
        stream.get_mut().extend(result("b", None));
        transcript.read(&mut stream).unwrap();
        assert!(transcript.agent_running() && !transcript.command_running());
        stream.get_mut().extend(result("a", None));
        transcript.read(&mut stream).unwrap();
        assert!(!transcript.agent_running());
    }

    #[test]
    fn skips_oversized_partial_line_until_its_end() {
        let mut stream = Cursor::new(vec![b'x'; MAX_LINE + 10]);
        let mut transcript = Transcript::from_start();
        assert!(transcript.read(&mut stream).unwrap().is_empty());
        stream.get_mut().extend_from_slice(b"yyy\n");
        stream.get_mut().extend(tool("after", "Glob", json!({})));
        let events = transcript.read(&mut stream).unwrap();
        assert_eq!(
            actions(&events),
            [
                (Category::Progress, Action::Search),
                (Category::Detail, Action::Search)
            ]
        );
    }

    #[test]
    fn recognises_test_commands() {
        for command in [
            "npm test",
            "pnpm run test",
            "python -m pytest -q",
            "uv run pytest",
            "cd a && go test ./...",
            "npx vitest run",
            "cargo nextest run",
            "dotnet test",
        ] {
            assert!(is_test_command(command), "{command}");
        }
        for command in [
            "npm install",
            "cargo build",
            "echo test",
            "git commit -m test",
        ] {
            assert!(!is_test_command(command), "{command}");
        }
    }
}
