# Contributing to Agent Snitch

Thanks for helping Gecko gossip better. Bug reports, ideas, new languages, new
characters and code are all welcome.

## Ground rules

- Agent Snitch never interferes with the agent, never needs the agent reconfigured, and
  never sends anything off the machine. Changes should keep it that way.
- Every user-facing string goes through a locale file (`locales/*.toml`), never into code.
- Keep it light: one small executable, little memory while quiet.

## No Rust needed

- **A language**: copy [`locales/en.toml`](locales/en.toml) to `locales/<code>.toml`, set
  `[meta]` and translate. Try it first from `%APPDATA%\AgentSnitch\locales\` with
  *Reload settings and lines*, then add it to `BUILT_IN` in `src/locale.rs`.
- **A character**: copy [`characters/gecko`](characters/gecko); the README explains the
  layers. Check your art with `agent-snitch --sheet <folder> sheet.png 1.5`, and only
  submit art you made or may share under the MIT license.
- **Better lines**: funnier quips are always welcome. Write them the way people talk;
  symbols trip up the voice.

## Building

Windows 10/11 with the [Rust toolchain](https://rustup.rs) and the Visual Studio C++
build tools:

```sh
cargo build
cargo test
cargo fmt
cargo clippy --all-targets -- -D warnings
```

`agent-snitch 2> gecko.log` writes every spoken line to a log, which is handy while
working on events or lines. CI runs the same checks on every pull request.

## Pull requests

- One topic per pull request, with a short description of what changes for the user.
- Add or update tests for behaviour changes (parsing, pacing, lines).
- Update the README or `PLAN.md` when a user-visible feature changes.

By contributing you agree that your contribution is licensed under the [MIT License](LICENSE).

## Releasing

Bump `version` in `Cargo.toml`, commit, then tag and push:

```sh
git tag v0.2.0
git push origin v0.2.0
```

CI checks that the tag matches `Cargo.toml`, builds, tests, and attaches
`agent-snitch.exe` and its SHA-256 to a draft release with generated notes. Edit the
notes and publish the draft on GitHub.
