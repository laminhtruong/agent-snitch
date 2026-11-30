# Agent Snitch — Plan

## Goal

A fun companion, not a monitoring tool: a gecko that watches AI coding agents work and
gossips about it out loud, so watching the terminal is optional and waiting is less boring.

Constraints:
- Never interfere with the agent and never require changing its configuration.
- Zero tokens: no LLM calls, nothing sent off the machine. Speech is synthesised locally.
- One small native executable; no Python, Node or installer prerequisites.
- Open source; every user-facing string localisable; any sherpa-onnx voice pluggable.

## Status (2026-11-30)

Rust rewrite done; the Python prototype was removed (it remains in git history).

| Area | State |
| :--- | :--- |
| Claude Code transcripts | Main sessions and subagents; skips history, partial and oversized lines |
| Events | read, search, edit, shell, test started / passed / failed, tool error, web, subagent spawned, turn finished |
| Needs you / stuck | Reads `~/.claude/sessions/<pid>.json` (`status`, `waitingFor`): permission, plan approval, question after 6 s, one reminder after 2 min; long command (90 s), silent working session (3 min); chime first; names the project when several sessions run; `~/.claude-<name>` accounts and extra folders |
| Pacing | 5 switches (needs you, progress, errors, every action, turn finished); batching, stale-drop, de-duplication |
| Commentary | opener + event + quip, never the same line twice in a row; read counts, failure streaks, "finally passed after N failures" |
| Localisation | `en`, `vi` built in; lines can say `{me}` (the character's name); user files override per key or add languages; follows the Windows locale or the menu choice |
| Voice | Supertonic 3 (31 languages), or Piper vais1000 for Vietnamese, auto-downloaded with SHA-256 check; pitched up into a cartoon voice (`pitch`, pace kept); Vietnamese text turned into phonemes for Piper voices; custom VITS/Piper, Matcha, Kokoro, Kitten or Supertonic models, global or per language; model-free babble for any language; unloads after 5 idle minutes |
| Settings | Settings window (double-click or menu): language, character, what to speak about, voice model, speaker, speed, pitch, adding a model of your own |
| Overlay | Win32 layered window with per-pixel alpha, per-monitor DPI (crisp at any scaling), drag, poke, localised right-click menu, single instance, position remembered |
| Characters | Layered SVG/PNG parts + `character.toml`; Gecko, Parrot, Cat, Penguin and Capybara built in, user folders add or replace; character menu; `--sheet` preview; each suggests a voice (speaker, speed, pitch) under the settings window's choices |
| Sidekick | While a subagent works (an `Agent` call without its result, or a subagent transcript that wrote in the last 15 s or runs a command), a 60% size second character stands beside the main one in a click-through window, reacts to the subagent's actions; when they are done it reports back in its own voice (with the *Turn finished* switch on), grumbling at random, more often after many jobs in ten minutes, then leaves |
| Animation | Random blinks, eyes follow the mouse then glance around, lip-sync from the voice's loudness envelope, per-event expressions with priority and motion (hop, jolt, shake, wiggle, dangle…), falls asleep when idle; 30 fps while moving, 10 fps while breathing |
| Tests | 49 unit tests (`cargo test`) |
| Release | v0.1.0 published; pushing a `v*` tag builds, checks the version and attaches the exe and its SHA-256 to a draft release |

### Measurements (24-thread desktop, Windows 11)

| | Value |
| :--- | :--- |
| Executable | 23.5 MB, static C runtime, depends only on system DLLs |
| Drawing a frame | ~0.6 ms (Gecko at 150% scaling) |
| Voice load | 0.6 s (reload after unload 0.85 s) |
| Synthesis | 1.0–2.5 s for 8.5 s of audio |
| Memory while talking | ~270–330 MB (the ONNX model) |
| Memory after unload | ~17–20 MB private |

Language choice does not change speed: the heavy part is ONNX Runtime either way. Rust
was chosen for a small single binary, low idle memory and direct Win32 access.

## Risks

| Risk | Mitigation |
| :--- | :--- |
| Claude Code's transcript format is internal and may change | Lenient parsing; tests on representative records; optional hooks channel (below) |
| The session status file is internal too | Every field optional; only files of live processes count; without it the other reports still work |
| Unsigned executables trigger SmartScreen | Ship through package managers (no browser download mark); SignPath Foundation offers free signing for open source |
| Built-in voice lacks Chinese and Thai | Per-language custom models |

## Next

1. **Distribution**: binaries are published from tags (done); next, a Scoop manifest and
   winget, then a PyPI wheel via `maturin` (`uv tool install agent-snitch`).
2. **Speech bubble** showing the last line next to Gecko, and a "mute for 30 minutes" item.
   A babble toggle in the menu.
3. **Session recap** when a turn ends: files changed, errors, tokens; a context-left warning
   before compaction.
4. **More agents** with JSONL transcripts: Codex CLI (`~/.codex/sessions`), Gemini CLI.
   Introduce a `Source` trait when the second one lands.
5. **Claude Code hooks** as an optional, documented event channel.
6. **Personalities**: alternative line sets per locale (polite, savage, pirate…).
7. **macOS** (the core is platform-neutral; overlay and audio output need a port).
8. Cursor/Windsurf (state lives in SQLite; harder).

## Decisions

- **No local LLM for commentary.** Gemma 3 270M (Q4_0 and IQ2_XXS) produced off-topic
  lines or repeated the prompt's example; hand-written lines fitted every situation better.
- **No Tauri.** WebView2 alone costs ~80–150 MB; a raw Win32 layered window is lighter
  and renders alpha edges cleanly.
- **Polling over file-system notifications.** A few hundred `stat` calls every 0.5 s cost
  nothing and never miss a change.
- **No Edge-TTS.** Unofficial API and it sends text off the machine.
