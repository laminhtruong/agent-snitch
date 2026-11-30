import argparse
import json
import os
from pathlib import Path
import re
from tempfile import TemporaryDirectory
from threading import Event, Lock
import time

from commentary import Activity, Batch, Commentator, DEMO, spoken_filename
from voice import Voice, model_folder

MASCOT = Path(__file__).resolve().parent / "mascot-overlay.png"
LABELS = {"progress": "Tiến độ", "error": "Lỗi", "detail": "Từng thao tác", "done": "Xong lượt"}
TOOLS = {"Read": "read", "Glob": "search", "Grep": "search", "Edit": "edit", "Write": "edit"}
TEST_COMMAND = re.compile(
    r"^\s*(?:npm\s+(?:run\s+)?test\b|(?:pnpm|yarn|bun)\s+(?:run\s+)?test\b|"
    r"(?:python(?:3)?\s+-m\s+)?pytest\b|dotnet\s+test\b|cargo\s+test\b|go\s+test\b)"
)
MAX_LINE = 1024 * 1024


class Transcript:
    def __init__(self, offset, discard=False):
        self.offset = offset
        self.discard = discard
        self.seen = {}
        self.tool_actions = {}

    @classmethod
    def at_end(cls, stream):
        end = stream.seek(0, os.SEEK_END)
        if end:
            stream.seek(-1, os.SEEK_END)
        return cls(end, bool(end and stream.read(1) != b"\n"))

    def events(self, stream):
        if stream.seek(0, os.SEEK_END) < self.offset:
            self.offset = 0
            self.discard = False
        stream.seek(self.offset)
        # shortcut: a 1 MiB line cap keeps huge tool outputs cheap; revisit if they hide useful errors.
        for _ in range(200):
            line = stream.readline(MAX_LINE + 1)
            if not line:
                break
            complete = line.endswith(b"\n")
            if not complete and not self.discard and len(line) <= MAX_LINE:
                break
            self.offset = stream.tell()
            if self.discard or len(line) > MAX_LINE:
                self.discard = not complete
                continue
            try:
                record = json.loads(line)
            except (ValueError, UnicodeError):
                continue
            for event_id, category, activity in transcript_events(record, self.tool_actions):
                if event_id in self.seen:
                    continue
                self.seen[event_id] = None
                if len(self.seen) > 4096:
                    del self.seen[next(iter(self.seen))]
                yield category, activity


def transcript_events(record, tool_actions):
    if not isinstance(record, dict) or record.get("type") not in {"assistant", "user"}:
        return
    message = record.get("message")
    if not isinstance(message, dict) or not isinstance(message.get("content"), list):
        return
    session = record.get("sessionId")
    session = session if isinstance(session, str) else ""
    for block in message["content"]:
        if not isinstance(block, dict):
            continue
        if block.get("type") == "tool_use" and isinstance(block.get("id"), str):
            name = block.get("name")
            if not isinstance(name, str):
                continue
            action = TOOLS.get(name)
            tool_input = block.get("input")
            tool_input = tool_input if isinstance(tool_input, dict) else {}
            if name in {"Bash", "PowerShell"}:
                command = tool_input.get("command")
                action = "test" if isinstance(command, str) and TEST_COMMAND.match(command) else "shell"
            if action:
                subject = spoken_filename(tool_input.get("file_path")) if action in {"read", "edit"} else ""
                activity = Activity(action, subject, session)
                tool_actions[block["id"]] = action
                if len(tool_actions) > 4096:
                    del tool_actions[next(iter(tool_actions))]
                yield ("tool", block["id"]), "progress", activity
                yield ("detail", block["id"]), "detail", activity
        elif block.get("type") == "tool_result":
            tool_id = block.get("tool_use_id")
            if isinstance(tool_id, str):
                is_test = tool_actions.get(tool_id) == "test"
                if block.get("is_error") is True:
                    action = "test-error" if is_test else "error"
                    yield ("error", tool_id), "error", Activity(action, session=session)
                elif is_test and block.get("is_error") in (False, None):
                    yield ("test-ok", tool_id), "progress", Activity("test-ok", session=session)
    if record["type"] == "assistant" and message.get("stop_reason") == "end_turn":
        message_id = message.get("id") or record.get("uuid")
        if isinstance(message_id, str):
            yield ("done", message_id), "done", Activity("done", session=session)


class Watcher:
    def __init__(self, projects):
        self.projects = projects
        self.started = time.time()
        self.transcripts = {}
        for path in self.projects.glob("*/*.jsonl"):
            try:
                with path.open("rb") as stream:
                    self.transcripts[path] = Transcript.at_end(stream)
            except OSError:
                continue

    def events(self):
        for path in self.projects.glob("*/*.jsonl"):
            try:
                info = path.stat()
                transcript = self.transcripts.get(path)
                if transcript is not None and info.st_size == transcript.offset:
                    continue
                with path.open("rb") as stream:
                    if transcript is None:
                        transcript = (Transcript(0) if info.st_mtime >= self.started
                                      else Transcript.at_end(stream))
                        self.transcripts[path] = transcript
                    yield from transcript.events(stream)
            except OSError:
                continue


class Announcer:
    def __init__(self, progress_seconds):
        self.enabled = {"progress", "error"}
        self.interval = {"progress": progress_seconds, "error": 30, "detail": 8, "done": 15}
        self.next_time = dict.fromkeys(self.interval, 0)
        self.pending = {}
        self.active = None
        self.busy_until = 0

    def accept(self, category, activity, now):
        if category in self.enabled:
            batch = self.pending.get(category)
            if (batch is not None and now - batch.received <= self.interval[category]
                    and batch.latest.session == activity.session):
                batch.add(activity, now)
            else:
                self.pending[category] = Batch(activity, now)

    def toggle(self, category):
        if category in self.enabled:
            self.enabled.remove(category)
            self.pending.pop(category, None)
            if self.active == category:
                self.active = None
                self.busy_until = 0
                return True
        else:
            self.enabled.add(category)
        return False

    def next_report(self, now):
        if now < self.busy_until:
            return None
        self.active = None
        for category in ("error", "done", "progress", "detail"):
            if category not in self.pending:
                continue
            batch = self.pending[category]
            if now - batch.received > self.interval[category]:
                del self.pending[category]
            elif now >= self.next_time[category]:
                del self.pending[category]
                if category in {"progress", "detail"}:
                    other = "detail" if category == "progress" else "progress"
                    duplicate = self.pending.get(other)
                    if duplicate is not None and duplicate.latest is batch.latest:
                        del self.pending[other]
                self.active = category
                self.next_time[category] = now + self.interval[category]
                return batch
        return None


def play(path, synchronous=False):
    import winsound

    flags = winsound.SND_FILENAME | winsound.SND_NODEFAULT
    if not synchronous:
        flags |= winsound.SND_ASYNC
    winsound.PlaySound(str(path), flags)


def run_overlay(projects, announcer):
    from ctypes import byref, windll, wintypes
    from threading import Thread
    import tkinter as tk
    import winsound

    stop = Event()
    preview_requested = Event()
    audio_lock = Lock()
    voice_status = "Đang chuẩn bị giọng Việt…"

    def update_voice_status(message):
        nonlocal voice_status
        voice_status = message

    def voice_demo():
        with audio_lock:
            announcer.active = None
            announcer.busy_until = 0
            winsound.PlaySound(None, 0)
            preview_requested.set()

    def toggle(category):
        with audio_lock:
            if announcer.toggle(category):
                winsound.PlaySound(None, 0)

    def announce():
        watcher = Watcher(projects)
        commentator = Commentator()
        voice = None
        should_prepare = True
        with TemporaryDirectory(prefix="agent-snitch-") as temp:
            wav = Path(temp) / "speech.wav"
            while not stop.is_set():
                if voice is None and (should_prepare or preview_requested.is_set()):
                    should_prepare = False
                    try:
                        voice = Voice(model_folder(), update_voice_status)
                        update_voice_status("Giọng Việt offline · Supertonic 3")
                    except (OSError, RuntimeError, ImportError):
                        preview_requested.clear()
                        update_voice_status("Chưa mở được giọng · bấm Nghe thử để thử lại")
                now = time.monotonic()
                for category, activity in watcher.events():
                    with audio_lock:
                        announcer.accept(category, activity, now)
                text = None
                category = None
                if voice is not None:
                    with audio_lock:
                        if preview_requested.is_set():
                            preview_requested.clear()
                            text = DEMO
                        elif report := announcer.next_report(time.monotonic()):
                            category = announcer.active
                            text = commentator.describe(report, category)
                if text and not stop.is_set():
                    try:
                        duration = voice.synthesize(text, wav)
                        with audio_lock:
                            if (not stop.is_set() and not preview_requested.is_set()
                                    and (category is None or category == announcer.active)):
                                play(wav)
                                announcer.busy_until = time.monotonic() + duration
                                update_voice_status("Giọng Việt offline · Supertonic 3")
                    except (OSError, RuntimeError):
                        update_voice_status("Lỗi phát giọng · bấm Nghe thử để thử lại")
                stop.wait(0.5)

    transparent = "#ff00ff"
    root = tk.Tk(className="AgentSnitch")
    root.withdraw()
    root.title("Agent Snitch · Tắc Kè Mách Lẻo")
    root.configure(bg=transparent)
    root.overrideredirect(True)
    root.attributes("-topmost", True, "-transparentcolor", transparent)
    image = tk.PhotoImage(master=root, file=str(MASCOT))
    width, height = image.width(), image.height() + 8
    canvas = tk.Canvas(root, width=width, height=height, bg=transparent,
                       borderwidth=0, highlightthickness=0, cursor="fleur")
    canvas.pack()
    sprite = canvas.create_image(0, 4, image=image, anchor="nw")
    root.geometry(f"{width}x{height}+{root.winfo_screenwidth() - width - 32}"
                  f"+{root.winfo_screenheight() - height - 80}")

    menu = tk.Menu(root, tearoff=False)
    menu.add_command(label="Nghe thử giọng Tắc Kè", command=voice_demo)
    menu.add_separator()
    settings = {}
    for category, label in LABELS.items():
        settings[category] = tk.BooleanVar(root, value=category in announcer.enabled)
        menu.add_checkbutton(label=label, variable=settings[category],
                             command=lambda category=category: toggle(category))
    menu.add_separator()
    menu.add_command(label=voice_status, state="disabled")
    status_item = menu.index("end")
    menu.configure(postcommand=lambda: menu.entryconfigure(status_item, label=voice_status))
    menu.add_command(label="Thoát", command=root.destroy)

    root.deiconify()
    root.update_idletasks()
    user32 = windll.user32
    user32.GetAncestor.argtypes = (wintypes.HWND, wintypes.UINT)
    user32.GetAncestor.restype = wintypes.HWND
    user32.GetWindowRect.argtypes = (wintypes.HWND, wintypes.LPRECT)
    user32.SetWindowPos.argtypes = (wintypes.HWND, wintypes.HWND, wintypes.INT,
                                   wintypes.INT, wintypes.INT, wintypes.INT, wintypes.UINT)
    window = user32.GetAncestor(root.winfo_id(), 2)  # GA_ROOT: Tk's outer window.
    drag_offset = None

    def grab(event):
        nonlocal drag_offset
        bounds = wintypes.RECT()
        if user32.GetWindowRect(window, byref(bounds)):
            drag_offset = (event.x_root - bounds.left, event.y_root - bounds.top)

    def drag(event):
        if drag_offset is not None:
            # Absolute Win32 coordinates support monitors to the left or above the primary.
            user32.SetWindowPos(window, None, event.x_root - drag_offset[0],
                                event.y_root - drag_offset[1], 0, 0, 0x15)

    def release(event):
        nonlocal drag_offset
        drag_offset = None

    def open_menu(event):
        try:
            menu.tk_popup(event.x_root, event.y_root)
        finally:
            menu.grab_release()

    def bounce():
        now = time.monotonic()
        with audio_lock:
            talking = now < announcer.busy_until
        lift = (0, 2, 4, 2)[int(now * 12) % 4] if talking else 0
        canvas.coords(sprite, 0, 4 - lift)
        root.after(80, bounce)

    canvas.bind("<ButtonPress-1>", grab)
    canvas.bind("<B1-Motion>", drag)
    canvas.bind("<ButtonRelease-1>", release)
    canvas.bind("<ButtonRelease-3>", open_menu)
    root.bind("<Escape>", lambda event: root.destroy())
    root.after(80, bounce)
    worker = Thread(target=announce, daemon=True)
    worker.start()
    try:
        root.mainloop()
    finally:
        stop.set()
        with audio_lock:
            winsound.PlaySound(None, 0)


def main():
    parser = argparse.ArgumentParser(description="Agent Snitch — bình luận hoạt động Claude Code.")
    parser.add_argument("--demo", action="store_true", help="Phát thử giọng Việt rồi thoát.")
    parser.add_argument("--progress-seconds", type=int, default=60, metavar="N",
                        help="Số giây tối thiểu giữa các tin tiến độ (mặc định: 60).")
    args = parser.parse_args()
    if args.progress_seconds < 5:
        parser.error("--progress-seconds phải từ 5 trở lên.")
    if args.demo:
        with TemporaryDirectory(prefix="agent-snitch-") as temp:
            wav = Path(temp) / "speech.wav"
            Voice(model_folder()).synthesize(DEMO, wav)
            play(wav, synchronous=True)
        return

    config = Path(os.environ.get("CLAUDE_CONFIG_DIR") or Path.home() / ".claude")
    run_overlay(config / "projects", Announcer(args.progress_seconds))


if __name__ == "__main__":
    main()
