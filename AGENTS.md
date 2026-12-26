# Agent guide for this plugin

This repository is a plugin for [Soulshale](https://github.com/hthoene/soulshale), a Minecraft Java
server. Before you change anything, read
[Building plugins with an AI agent](https://github.com/hthoene/soulshale/blob/dev/docs/plugins-agents.md)
and [docs/development.md](docs/development.md).

## This plugin

- Kind: native (Rust), `threading = "concurrent"`, `sleep-safe`
- Oldest Soulshale release supported: `v0.1.0-beta.39+mc26.4.1` (the SDK is pinned to it in
  `Cargo.toml`)
- Build: `cargo build --release`, `scripts/package.sh`
- Test: `cargo test` for the logic; on a local server with
  [soulshale-bots](https://github.com/hthoene/soulshale-bots) and two worlds

## Rules

- **Look it up, don't guess.** Check every API in the SDK source or `cargo doc`; do not assume a
  Paper API exists.
- **No main thread.** Never block in a callback. Files, HTTP and rendering run on SoulMap's own
  threads; what needs a world or player goes through `scheduler::run_on`.
- **Release your own locks before calling into the server.**
- **No panics on input.** Check lengths and ranges of everything from players, files, resource
  packs, chunks and HTTP requests.
- **The map is on the open internet.** Soul2Web serves it; HTTP, limits and connections are its
  job. Every new answer needs a bound on memory and time, no path may leave its folder, a folder
  given to Soul2Web holds only what anybody may read, and nothing about hidden players or worlds without a map may get
  out. Text from players and other plugins is escaped before it becomes HTML.
- **Hot paths stay cheap.** Placeholders answer from data that is ready.
- **Texts** go to `lang/en_us.json` and `lang/de.json`; a test compares both with the code.
- **Docs stay true.** Commands, permissions, placeholders and settings are checked against `docs/`
  by tests. Add an entry to `CHANGELOG.md`.
- **Compatibility.** SemVer; keep the SDK pinned to the oldest supported release.
- **Do not put Minecraft's files into the repository or the package.** The client is downloaded only
  with the admin's consent (`accept-download`).
- **BlueMap's notices stay**: `NOTICE.md`, `webapp/LICENSE`, the line in the web app's menu.
  `webapp/` and `assets/extensions/` are BlueMap's: change them as little as possible. SoulMap's
  own parts are `webapp/src/js/soulmap/`, `webapp/src/components/SoulMap/` and
  `webapp/src/scss/soulmap.scss`.

## Code rules

- Everything in the repository is in English: code, names, comments, logs, docs, commits.
  Translations in `lang/` are the exception; English is always among them.
- Rust, edition 2024, the toolchain of `rust-toolchain.toml`.
- At most **400 lines per file and 80 per function** (tests do not count).
- Before every handover: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
  `cargo test`.
- No `unwrap`, `expect` or `panic` outside of tests. Return errors and log them understandably.
- Never block the server: files and network in the background; no own lock across a server call.
- Unit tests for all logic, then a run on a test server with bots and two worlds.
- Dependencies only when really needed, with a fitting licence, a fixed version and `Cargo.lock`
  in the repository.
- Never: secrets in the code, dead code, copied blocks.

## Layout

| Place | Job |
|---|---|
| `src/lib.rs` | Declares the modules and exports the plugin, nothing else |
| `src/config.rs`, `src/map_config.rs` | Typed settings with defaults and `config-version` |
| `src/logic/` | Rules and drawing without the server, fully testable; it uses no other module |
| `src/engine/` | What is drawn when, on own threads, and the maps' tiles |
| `src/plugin/`, `src/commands/`, `src/events/`, `src/tools.rs`, `src/tools/` | The connection to the game: the only users of the SDK's server calls |
| `src/storage/` | Saving and loading files |
| `src/web/` | What the map's address answers |
| `src/tools.rs`, `src/tools/` | The functions for AI agents (`soulmap:tools`), listed in `src/logic/tools.rs` and `docs/agents.md`; they change things the way the commands do |
| `src/placeholders.rs` | The values of `%soulmap_…%` |

A new feature gets its own file. `unsafe` only in `src/plugin/world.rs`, where the SDK's strings
need it.

## Before a release

Run the checklist in
[Before publishing](https://github.com/hthoene/soulshale/blob/dev/docs/plugins-agents.md#10-before-publishing).
