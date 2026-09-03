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
# edit .env
cargo run --release
```

The default application file is `.nekos/nekos.sqlite3`. SQLite owns that file together with its `-wal` and `-shm` companions; move or back up all three as a unit while the runtime is stopped.

Commands:

```text
:new
:load [session]
:fork <turn>
:debug state
:debug history
:canon [replacement text]
:quit
```

A single input may batch dialogue and actions for multiple characters together with any number of world events. Text wrapped in `[...]` denotes a world event, text wrapped in `*...*` denotes a character action or emotion, and unmarked attributed text denotes dialogue. A generated option may contain the same mixture; entering its number submits the preserved input verbatim.

Configuration is available through `--help` and environment variables prefixed with `NEKOS_`. Simulator and Renderer models can be selected independently. Model instructions and the default Renderer style are loaded from `prompts.toml`; use `--prompt-config <path>` or `NEKOS_PROMPT_CONFIG` to select another file.

## Verify

```shell
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
```
