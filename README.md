# NEKOS

NEKOS is a single-process CLI runtime for a persistent generative role-playing world. It implements the architecture in [mvp-technical-design.md](mvp-technical-design.md): a World Simulator resolves canonical state and character cognition, then a Renderer presents the already-resolved turn. Both archives, the world clock, and the session head commit in one SQLite transaction.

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

Ordinary input is role-play dialogue or an action intent. Text wrapped in `*...*` is sent to the Simulator as an absolute world override. Entering a displayed option number submits its preserved high-level intent.

Configuration is available through `--help` and environment variables prefixed with `NEKOS_`. Simulator and Renderer models can be selected independently.

## Verify

```shell
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
```
