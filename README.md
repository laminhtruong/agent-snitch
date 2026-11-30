<p align="center"><img src="assets/mascot-overlay.png" width="110" alt="Gecko, the Agent Snitch mascot"></p>

# Agent Snitch

[![CI](https://github.com/laminhtruong/agent-snitch/actions/workflows/ci.yml/badge.svg)](https://github.com/laminhtruong/agent-snitch/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A little gecko that sits on your screen, watches your AI coding agent work, and gossips
about it out loud, so you can look away from the terminal.

> *"Psst, boss! Claude has read 3 times, most recently auth dot ts. The detective is on the case!"*
>
> *"After 2 failures, the tests finally pass. A small round of applause, please!"*
>
> *"Ding ding! Claude in agent snitch is waiting for your permission. Go on, take a look."*

- **Offline and free.** No API key, no tokens, nothing leaves your machine. The voice is
  synthesised locally, pitched up into a little cartoon gecko.
- **Calls you when it matters.** A chime and a heads-up when a session waits for your
  permission, a plan approval or an answer, and when one seems stuck.
- **Hands off.** It only reads the files your agent already writes. No hooks, no
  agent configuration.
- **Small.** One ~23 MB executable. While quiet it unloads its voice and needs about 20 MB of memory.
- **Localised.** English and Vietnamese built in. Add a language or rewrite every line
  with a TOML file.
- **Alive.** Gecko blinks, follows your mouse with its eyes, moves its mouth with the
  voice, and pulls a face at what the agent does: wide-eyed when tests fail, star-eyed
  when they pass, dizzy when you drag it around.
- **A sidekick for subagents.** While a subagent works, a smaller friend stands beside
  Gecko and reacts to what the subagent does. When the work is done it reports back in
  its own voice, now and then grumbling about being overworked, then leaves.
- **Bring your own character.** Gecko, Parrot, Cat, Penguin and Capybara are built in,
  each with its own voice; drop in a folder of layered art (SVG or PNG) to add your own.
- **Bring your own voice.** Any sherpa-onnx TTS model (VITS/Piper, Matcha, Kokoro,
  Kitten, Supertonic), globally or per language, or cartoon *babble* that needs no
  download and speaks every language.

Currently supports **Claude Code** (including its subagents, several sessions at once and
extra accounts in `~/.claude-<name>`) on **Windows 10/11**.

## What Gecko reports

| Switch | Default | What you hear |
| :--- | :--- | :--- |
| Needs you or stuck | on | A chime, then: a session waits for your permission, plan approval or answer (after 6 s, reminded once after 2 min); a command has run for 90 s; a working session has been silent for 3 min |
| Progress | on | At most one update a minute: reads, searches, edits, commands, test runs, web lookups, subagents |
| Errors | on | Failed tool calls and failing tests, with streaks ("failed 3 times in a row") |
| Every action | off | Each action as it happens |
| Turn finished | on | Claude finished answering |

Reports are batched, stale news is dropped, and the same action is never told twice.
When several sessions are open, Gecko says which project it is talking about. The
timings are in `config.toml` under `[attention]`.

## Install

Download `agent-snitch.exe` from the
[latest release](https://github.com/laminhtruong/agent-snitch/releases/latest) and run it;
there is nothing to install.

Or build from source with the [Rust toolchain](https://rustup.rs) and the Visual Studio
C++ build tools:

```sh
cargo build --release
target/release/agent-snitch.exe
```

The first build downloads the sherpa-onnx native libraries. The first run downloads the
Supertonic 3 voice (about 139 MiB), or for Vietnamese the Piper vais1000 voice (about
60 MiB), checked against SHA-256, into `%LOCALAPPDATA%\AgentSnitch`; after that
everything works offline.

## Use

- **Drag** Gecko anywhere; the position is remembered. **Click** to poke it.
- **Right-click** for a short menu: test the voice, *Settings…*, the voice status, quit.
- **Double-click** (or *Settings…*) opens the settings window: language, character, which
  reports to speak, and the voice: model, speaker, speed and pitch, applied as you change
  them. *Add model…* takes the `.onnx` file of a sherpa-onnx voice and works out the rest
  from the files beside it.
- `agent-snitch --demo [--lang vi]` says one line and exits, handy for trying a voice.
- `agent-snitch 2> gecko.log` also writes every spoken line to a log.

## Customise

Everything lives in `%APPDATA%\AgentSnitch` (settings window → *Open settings folder*).
After editing, press *Reload settings and lines*. What you pick in the settings window is
kept in `state.json` and wins over `config.toml`'s voice until you press *Reset voice*.
*Reset all settings* starts everything over (the old `config.toml` is kept as
`config.toml.bak`).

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
Supertonic 3, speaks 31 languages, including English, Japanese, Korean, French, German
and Spanish, but not Chinese or Thai. Vietnamese gets its own built-in voice, Piper
vais1000, trained on Vietnamese only; Agent Snitch turns the text into the phonemes it
expects (sherpa-onnx 2 no longer ships espeak-ng), so Vietnamese Piper voices you add
work too, while Piper voices in other languages need a `lexicon`. For those, or simply a voice you
like better, download a
[sherpa-onnx model](https://k2-fsa.github.io/sherpa/onnx/tts/pretrained_models/index.html),
unpack it and pick its `.onnx` file with *Add model…* in the settings window, or describe
it in `config.toml` (also the way to give one language its own voice):

```toml
# Use a Piper voice for Chinese only
[voices.zh.model]
kind = "vits"
folder = 'D:\tts\vits-piper-zh_CN-huayan-medium'
model = "zh_CN-huayan-medium.onnx"
tokens = "tokens.txt"
data_dir = "espeak-ng-data"
```

Gecko can pitch its voice up to sound small and cartoonish while keeping its pace;
`pitch = 1.0` (the default) gives the model's own voice, `1.3` a little gecko, `1.5` a
chipmunk:

```toml
[voice]
speed = 1.25
pitch = 1.3
speaker = 1   # Supertonic has 10 speakers, 0 to 9
```

No download at all: set the voice to *babble*, one pitched blip per syllable, in any
language, with lip-sync, but no words. `speaker` (0 to 9) sets the pitch.

```toml
[voice]
speaker = 3
[voice.model]
kind = "babble"
```

### Characters

A character is a folder of layered art and a `character.toml`. Every part is drawn on
the same canvas as `body` (same SVG viewBox or PNG size), so parts line up without
coordinates:

```
%APPDATA%\AgentSnitch\characters\<id>  character.toml        name, size, voice, sidekick, expressions, which event shows which expression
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
start.

A character can suggest how it sounds and who keeps it company:

```toml
sidekick = "parrot"   # the character shown beside it while a subagent works

[voice]
speaker = 3     # Supertonic and babble speakers, 0 to 9
speed = 1.4
pitch = 1.35
```

Speaker, speed and pitch picked in the settings window win over the character's; *Reset
voice* there hands them back.

To check your art, render every expression into one picture:

```sh
agent-snitch --sheet path\to\my-character sheet.png 1.5
```

The built-in bodies were generated with an image model with the face left blank; the
eyes and mouths are hand-written SVG so they line up exactly and can move.

## How it works

```
~/.claude/projects/**/*.jsonl ──▶ watcher ──┐
   (Claude Code transcripts)      (new lines) │
                                              ├─▶ announcer ──▶ commentator ──▶ voice ──▶ speakers
~/.claude/sessions/*.json ──────▶ sessions ───┘   (batching,    (locale lines,  (sherpa-onnx
   (busy / idle / waiting)       (waits, stuck)    pacing)       test stories)   or babble, rodio)
```

| File | Role |
| :--- | :--- |
| [`src/transcript.rs`](src/transcript.rs) | Parses new transcript lines into events; skips history and oversized lines |
| [`src/watcher.rs`](src/watcher.rs) | Finds transcripts, including subagent ones, and when each session last wrote |
| [`src/sessions.rs`](src/sessions.rs) | Reads session status files: waiting for you, long commands, silence |
| [`src/announcer.rs`](src/announcer.rs) | Decides what to say and when |
| [`src/commentary.rs`](src/commentary.rs) | Builds the sentence from locale lines |
| [`src/locale.rs`](src/locale.rs) | Loads and layers locale files |
| [`src/voice.rs`](src/voice.rs) | Downloads, loads, unloads and plays the voice; babble and the chime |
| [`src/character.rs`](src/character.rs) | Loads characters, rasterises their parts (resvg), draws a pose |
| [`src/animator.rs`](src/animator.rs) | Blinks, glances, lip-sync, reactions, squash and stretch |
| [`src/overlay.rs`](src/overlay.rs) | The on-screen character and its sidekick (Win32 layered windows, per-monitor DPI) and the menu |
| [`src/settings.rs`](src/settings.rs) | The settings window (Win32 controls) |
| [`src/config.rs`](src/config.rs) | `config.toml` and remembered state |

Run the tests with `cargo test`.

## Privacy

Agent Snitch reads Claude Code transcripts and session status files on your machine and
never sends them anywhere. The only network access is the one-time voice download from
Hugging Face (none at all with the babble voice).

## Roadmap

See [PLAN.md](PLAN.md).

## Contributing

Issues and pull requests are welcome; see [CONTRIBUTING.md](CONTRIBUTING.md). New
languages and characters are especially welcome and need no Rust.

## License

[MIT](LICENSE). The built-in voices are downloaded at run time and come with their own
licenses; check them before redistributing the model files. The Vietnamese voice is
trained on the [VAIS-1000](https://ieee-dataport.org/documents/vais-1000-vietnamese-speech-synthesis-corpus)
corpus (CC BY 4.0). The Vietnamese phoneme tables in `src/vietnamese/tables.rs` were
derived from espeak-ng's output. Agent Snitch is not
affiliated with Anthropic.
