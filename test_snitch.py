import io
import json
from pathlib import Path
import tempfile
import unittest

from commentary import Activity, Commentator
from snitch import Announcer, Transcript, Watcher


def line(kind, content, **fields):
    return (json.dumps({"type": kind, "message": {"content": content, **fields}}) + "\n").encode()


def tool(tool_id, name, **inputs):
    return line("assistant", [{"type": "tool_use", "id": tool_id, "name": name, "input": inputs}])


class SnitchTests(unittest.TestCase):
    def test_watcher_ignores_history_and_reads_existing_and_new_sessions(self):
        with tempfile.TemporaryDirectory() as temp:
            project = Path(temp) / "project"
            project.mkdir()
            existing = project / "existing.jsonl"
            existing.write_bytes(tool("old", "Grep"))
            watcher = Watcher(Path(temp))
            self.assertEqual(list(watcher.events()), [])
            with existing.open("ab") as stream:
                stream.write(tool("new", "Edit"))
            (project / "new.jsonl").write_bytes(tool("test", "Bash", command="npm test"))
            self.assertCountEqual(list(watcher.events()), [
                ("progress", Activity("edit")), ("detail", Activity("edit")),
                ("progress", Activity("test")), ("detail", Activity("test")),
            ])
            self.assertEqual(list(watcher.events()), [])

    def test_split_line_and_repeated_tool_results(self):
        stream = io.BytesIO()
        transcript = Transcript(0)
        record = tool("call", "Read", file_path="đăng nhập.ts")
        stream.write(record[:-1])
        self.assertEqual(list(transcript.events(stream)), [])
        failure = line("user", [{"type": "tool_result", "tool_use_id": "call", "is_error": True}])
        done = line("assistant", [{"type": "text", "text": "Done"}], id="message", stop_reason="end_turn")
        stream.seek(0, io.SEEK_END)
        stream.write(record[-1:] + record + failure + failure + done + done)
        read = Activity("read", "đăng nhập chấm ts")
        self.assertEqual(list(transcript.events(stream)), [
            ("progress", read), ("detail", read),
            ("error", Activity("error")), ("done", Activity("done")),
        ])

    def test_test_results_are_distinguished_from_tool_start(self):
        failed = line("user", [{"type": "tool_result", "tool_use_id": "fail", "is_error": True}])
        passed = line("user", [{"type": "tool_result", "tool_use_id": "pass"}])
        transcript = io.BytesIO(
            tool("fail", "Bash", command="npm test") + failed +
            tool("pass", "Bash", command="npm test") + passed
        )
        self.assertEqual(list(Transcript(0).events(transcript)), [
            ("progress", Activity("test")), ("detail", Activity("test")), ("error", Activity("test-error")),
            ("progress", Activity("test")), ("detail", Activity("test")), ("progress", Activity("test-ok")),
        ])

    def test_mute_clears_pending_and_requests_stop_for_active_type(self):
        announcer = Announcer(60)
        announcer.accept("progress", Activity("read"), 0)
        self.assertEqual(announcer.next_report(0).latest.action, "read")
        announcer.busy_until = 4
        announcer.accept("error", Activity("error"), 1)
        announcer.accept("progress", Activity("edit"), 2)
        self.assertIsNone(announcer.next_report(2))
        self.assertTrue(announcer.toggle("progress"))
        self.assertEqual(announcer.next_report(2).latest.action, "error")
        announcer.toggle("progress")
        self.assertIsNone(announcer.next_report(60))

    def test_reports_context_after_cooldown_without_repeating_wording(self):
        announcer = Announcer(60)
        announcer.accept("progress", Activity("read", session="first"), 0)
        self.assertEqual(announcer.next_report(0).latest.action, "read")
        announcer.accept("progress", Activity("read", session="other"), 5)
        announcer.accept("progress", Activity("read", session="first"), 10)
        announcer.accept("progress", Activity("read", session="first"), 11)
        announcer.accept("progress", Activity("edit", "auth chấm ts", session="first"), 20)
        self.assertIsNone(announcer.next_report(59))
        report = announcer.next_report(60)
        self.assertEqual(report.latest.action, "edit")
        narrator = Commentator()
        first = narrator.describe(report, announcer.active)
        self.assertIn("hai lượt", first)
        self.assertIn("auth chấm ts", first)
        self.assertNotEqual(first, narrator.describe(report, announcer.active))

    def test_one_action_does_not_play_in_both_progress_and_detail(self):
        announcer = Announcer(60)
        announcer.toggle("detail")
        activity = Activity("edit", "auth chấm ts")
        announcer.accept("progress", activity, 0)
        announcer.accept("detail", activity, 0)
        self.assertEqual(announcer.next_report(0).latest, activity)
        self.assertIsNone(announcer.next_report(2))


if __name__ == "__main__":
    unittest.main()
