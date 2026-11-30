<p align="center"><img src="assets/mascot-overlay.png" width="110" alt="Gecko, the Agent Snitch mascot"></p>

# Agent Snitch

A little gecko that sits on your screen, watches your AI coding agent work, and gossips
about it out loud, so you can look away from the terminal.

> *"Psst, boss! Claude has read 3 times, most recently auth dot ts. The detective is on the case!"*
>
> *"After 2 failures, the tests finally pass. A small round of applause, please!"*

- **Offline and free.** No API key, no tokens, nothing leaves your machine. The voice is
  synthesised locally.
- **Hands off.** It only reads the transcripts your agent already writes. No hooks, no
  agent configuration.
- **Small.** One ~23 MB executable. While quiet it unloads its voice and needs about 20 MB of memory.
- **Localised.** English and Vietnamese built in. Add a language or rewrite every line
  with a TOML file.
- **Alive.** Gecko blinks, follows your mouse with its eyes, moves its mouth with the
  voice, and pulls a face at what the agent does: wide-eyed when tests fail, star-eyed
  when they pass, dizzy when you drag it around.
- **Bring your own character.** Gecko, Parrot, Cat, Penguin and Capybara are built in; drop in a folder of
  layered art (SVG or PNG) to add your own.
- **Bring your own voice.** Any sherpa-onnx TTS model (VITS/Piper, Matcha, Kokoro,
  Kitten, Supertonic), globally or per language.

Currently supports **Claude Code** (including its subagents) on **Windows 10/11**.

## What Gecko reports

| Switch | Default | What you hear |
| :--- | :--- | :--- |
| Progress | on | At most one update a minute: reads, searches, edits, commands, test runs, web lookups, subagents |
| Errors | on | Failed tool calls and failing tests, with streaks ("failed 3 times in a row") |
| Every action | off | Each action as it happens |
| Turn finished | off | Claude finished answering |

Reports are batched, stale news is dropped, and the same action is never told twice.

## Install

There is no release build yet. Build from source with the
[Rust toolchain](https://rustup.rs) and the Visual Studio C++ build tools:

```sh
cargo build --release
target/release/agent-snitch.exe
```

The first build downloads the sherpa-onnx native libraries. The first run downloads the
Supertonic 3 voice (about 139 MiB, checked against SHA-256) into
`%LOCALAPPDATA%\AgentSnitch`; after that everything works offline.

## Use

- **Drag** Gecko anywhere; the position is remembered. **Click** to poke it.
- **Right-click** for the menu: test the voice, switch report types, pick a language or
  a character, open the settings folder, reload settings, see the voice status, quit.
- `agent-snitch --demo [--lang vi]` says one line and exits, handy for trying a voice.
- `agent-snitch 2> gecko.log` also writes every spoken line to a log.

## Customise

Everything lives in `%APPDATA%\AgentSnitch` (menu → *Open settings folder*). After editing,
pick *Reload settings and lines*.

### Lines and languages

Built-in locales are in [`locales/`](locales). To change lines, create
`%APPDATA%\AgentSnitch\locales\<code>.toml` with only the keys you want to change:

```toml
# %APPDATA%\AgentSnitch\locales\en.toml
[talk]
openers = ["Yo boss!", "Gossip time!"]

[actions.test_error]
quips = ["Somebody call the fire brigade."]
```

A new language works the same way: `ja.toml` with a `[meta]` table (`name`,
`voice_lang`) and whatever you translate. Anything missing falls back to English.

### Voice

`config.toml` is created on first run with every option explained. The built-in voice,
Supertonic 3, speaks 31 languages, including English, Vietnamese, Japanese, Korean,
French, German and Spanish, but not Chinese or Thai. For those, or simply a voice you
like better, point Gecko at a
[sherpa-onnx model](https://k2-fsa.github.io/sherpa/onnx/tts/pretrained_models/index.html):

```toml
# Use a Piper voice for Chinese only
[voices.zh.model]
kind = "vits"
folder = 'D:\tts\vits-piper-zh_CN-huayan-medium'
model = "zh_CN-huayan-medium.onnx"
tokens = "tokens.txt"
data_dir = "espeak-ng-data"
```

### Characters

A character is a folder of layered art and a `character.toml`. Every part is drawn on
the same canvas as `body` (same SVG viewBox or PNG size), so parts line up without
coordinates:

```
%APPDATA%\AgentSnitch\characters\<id>  character.toml        name, size, expressions, which event shows which expression
  body.svg | body.png   everything that does not move, face left blank
  eyes/<state>          open, half, closed, happy, wide, star, dizzy, ...
  pupils                optional; moved to follow the mouse
  lids/<state>          optional; drawn over the pupils (half-closed, angry, ...)
  mouth/<shape>         closed, small, open, wide, o, smile, frown, ...
  extras/<name>         props such as sweat, zzz, sparkles
```

Copy [`characters/gecko`](characters/gecko) as a starting point; its `character.toml`
lists every setting. A folder with the id of a built-in character replaces it. Missing
mouth or eye shapes fall back to the nearest one, so four or five parts are enough to
start. To check your art, render every expression into one picture:

```sh
agent-snitch --sheet path	o\my-character sheet.png 1.5
```

The built-in bodies were generated with an image model with the face left blank; the
eyes and mouths are hand-written SVG so they line up exactly and can move.

## How it works

```
~/.claude/projects/**/*.jsonl ──▶ watcher ──▶ announcer ──▶ commentator ──▶ voice ──▶ speakers
   (Claude Code transcripts)      (new lines,  (batching,    (locale lines,  (sherpa-onnx,
                                  every 0.5 s)  pacing)       test stories)   rodio)
```

| File | Role |
| :--- | :--- |
| [`src/transcript.rs`](src/transcript.rs) | Parses new transcript lines into events; skips history and oversized lines |
| [`src/watcher.rs`](src/watcher.rs) | Finds transcripts, including subagent ones |
| [`src/announcer.rs`](src/announcer.rs) | Decides what to say and when |
| [`src/commentary.rs`](src/commentary.rs) | Builds the sentence from locale lines |
| [`src/locale.rs`](src/locale.rs) | Loads and layers locale files |
| [`src/voice.rs`](src/voice.rs) | Downloads, loads, unloads and plays the voice |
| [`src/character.rs`](src/character.rs) | Loads characters, rasterises their parts (resvg), draws a pose |
| [`src/animator.rs`](src/animator.rs) | Blinks, glances, lip-sync, reactions, squash and stretch |
| [`src/overlay.rs`](src/overlay.rs) | The on-screen character (Win32 layered window, per-monitor DPI) and its menu |
| [`src/config.rs`](src/config.rs) | `config.toml` and remembered state |

Run the tests with `cargo test`.

## Privacy

Agent Snitch reads Claude Code transcripts on your machine and never sends them anywhere.
The only network access is the one-time voice download from Hugging Face.

## Roadmap

See [PLAN.md](PLAN.md).
