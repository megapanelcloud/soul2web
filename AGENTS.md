# Agent guide for this plugin

This repository is a plugin for [Soulshale](https://github.com/hthoene/soulshale), a Minecraft
Java server. Before you change anything, read the guide
[Building plugins with an AI agent](https://github.com/hthoene/soulshale/blob/dev/docs/plugins-agents.md).
It explains owners and threads, where to look up events and functions, and the rules below
with examples.

## This plugin

- Kind: native (Rust). One web server for all plugins, and the crate they connect with
- Oldest Soulshale release supported: `v0.1.0-beta.39+mc26.4.1` (the SDK is pinned to it in
  `Cargo.toml`)
- Build: `cargo build --release`; `scripts/package.sh` writes the `.soul` package
- Test: `cargo test --workspace` for the logic; on a local server with `examples/demo`, a browser,
  and requests that try to get around the login, the origin check, the limits and the paths
- Licences: after every change of `Cargo.lock` or `rust-toolchain.toml` run
  `scripts/third-party-licenses.py` (Python 3) and commit `THIRD_PARTY_LICENSES`;
  `scripts/package.sh` packs it.

## Layout

| Where | What |
|---|---|
| `src/lib.rs` | Start and registration, nothing else |
| `src/config.rs` | `config.toml` into typed, checked settings |
| `src/logic/` | Logins, sessions, addresses, headers, forms: no calls to the server, unit-tested |
| `src/core.rs`, `src/game.rs` | What the parts share, and what asks the server about players |
| `src/commands/`, `src/events.rs`, `src/api.rs` | `/web`, events, the functions plugins call |
| `src/plugins.rs` | The connected plugins and the calls into them |
| `src/server/` | The web server: connections, routes, the JSON API, the way into a plugin |
| `src/server/apps/`, `src/server/files.rs` | The plugins' own addresses, and the folders served without the plugin |
| `src/storage/` | The only module that reads files, also those of served folders |
| `src/placeholders.rs` | The placeholder API |
| `api/` | The crate `soul2web-api` that other plugins use |
| `web/` | The interface in the browser, built into the library |
| `lang/` | Texts per language; English is always there |
| `examples/demo/` | A plugin that uses everything; keep it working |

A new feature gets a file of its own.

## Code rules

- Everything in the repository is in English: code, names, comments, logs, docs, commit messages.
  Translations are the only exception.
- Rust edition 2024; `rust-toolchain.toml` and the SDK tag follow the supported Soulshale release.
- At most 400 lines per file and 80 per function, tests not counted.
- Before handing over: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`.
- No `unwrap`, `expect` or `panic` outside tests. Return errors and log them so that they can be
  understood.
- Never block the server: files, databases and the internet belong in the background. Hold no lock
  of your own across a call into the server.
- No dupes: take items or money first, check that it worked, then give.
- Unit tests for all logic, and a run on a test server.
- Dependencies only when really needed, with a fitting licence, a fixed version and `Cargo.lock` in
  the repository.
- Never: credentials in the code, dead code, copied blocks.

## Rules of this plugin

- **Look it up, don't guess.** Check every API in the SDK source or `cargo doc --open`.
- **The web is hostile.** Every limit, check and default in `docs/SECURITY.md` is a promise: a
  change that touches one changes that file.
- **Rights with every request**, never remembered in the session. For a player who is away only
  what was answered with yes on leaving counts, for a limited time (`src/logic/access.rs`).
- **Text is text.** The interface puts nothing from a plugin or a player into the page as HTML, and
  loads nothing from other servers.
- **No server thread waits for the web**, and one plugin never waits for another.
- **The protocol only grows** within a major version: add fields and functions, never change the
  meaning of one, and keep `docs/PROTOCOL.md` and the crate in step.
- **Secrets** are never sent to the browser, logged or offered as placeholders.
- **Compatibility.** SemVer for the plugin, a changelog entry per release; keep the SDK pinned to
  the oldest supported Soulshale release.
- **Keep the docs true.** README: commands, permissions, config keys, placeholders, supported
  Soulshale versions.

## Before a release

Run the checklist in
[Before publishing](https://github.com/hthoene/soulshale/blob/dev/docs/plugins-agents.md#10-before-publishing).
To list the plugin on [soulshale.org/plugins](https://soulshale.org/plugins): public GitHub
repository, topic `soulshale-plugin`, a short description.
