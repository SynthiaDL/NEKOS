# NEKOS

NEKOS is a single-process CLI runtime for a persistent generative role-playing world. It implements the architecture in [mvp-technical-design.md](specs/mvp-technical-design.md): a World Simulator resolves canonical state and character cognition, then a Renderer presents the already-resolved turn. Both archives, the world clock, and the session's last turn commit in one SQLite transaction.

The complete list of runtime invariants, their enforcement mechanisms, and corresponding tests is maintained in [runtime-invariants.md](specs/runtime-invariants.md).

## Requirements

- Rust 1.98 (installed automatically by `rust-toolchain.toml` when using rustup)
- A C toolchain and CMake for the bundled SQLite/TLS dependencies (`sudo apt install build-essential cmake` on Debian/Ubuntu)
- An OpenAI-compatible Responses API that supports Structured Outputs
- `OPENAI_API_KEY`

## Run

```shell
cp .env.example .env
# edit .env and set OPENAI_API_KEY plus NEKOS_PLAYER_CHARACTER
cargo run --release
```

The default application file is `.nekos/nekos.sqlite3`. SQLite owns that file together with its `-wal` and `-shm` companions; move or back up all three as a unit while the runtime is stopped.

Commands:

```text
:new
:new <scene-id>
:scene load <path>
:scene list
:load [session]
:player [character]
:fork <turn>
:debug state
:debug history
:canon [replacement text]
:canon load <path>
:quit
```

A single input may batch dialogue and actions for multiple characters together with any number of world events. Text wrapped in `[...]` denotes a world event, text wrapped in `*...*` denotes a character action or emotion, and unmarked attributed text denotes dialogue. A generated option may contain the same mixture; entering its number submits the preserved input verbatim.

Scenes are immutable, reusable starting contexts. Load a TOML scene with `:scene load scenes/la-soleil-noon.toml`, then create a session with `:new la-soleil-noon`. A scene file contains `version`, `id`, `title`, optional `character_canon`, an RFC 3339 `current_time`, and a natural-language `context` that may embed earlier timestamps. See [la-soleil-noon.toml](scenes/la-soleil-noon.toml) for an example.

Character Canon can also be loaded from a UTF-8 text or Markdown file with `:canon load <path>`. For example: `:canon load canon/nekopara-characters.md`.

Every session has one persistent player-controlled character. Specify it with `--player-character <name>` or `NEKOS_PLAYER_CHARACTER` when creating a new session. Existing sessions created by older versions show `player=-` in `:load`; select one and run `:player <name>` before the next turn. Forks inherit the source session's player-controlled character.

Each turn stores the original user input, the Simulator response, and one mechanically calculated end time. The Simulator receives the complete timestamped transcript on the next turn and returns `elapsed_minutes`; there is currently no timeline extraction or compaction pipeline.

Configuration is available through `--help` and environment variables prefixed with `NEKOS_`. By default, the Simulator's final narrative is used directly without a Renderer model call. Set `NEKOS_RENDERER_ENABLED=true` to opt into the Renderer; Simulator and Renderer models can be selected independently. Model instructions and the default Renderer style are loaded from `prompts.toml`; use `--prompt-config <path>` or `NEKOS_PROMPT_CONFIG` to select another file.

## Verify

```shell
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
```
