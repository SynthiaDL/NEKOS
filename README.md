# NEKOS

NEKOS is a single-process CLI runtime for a persistent generative role-playing world. Its v2 turn pipeline uses a Gemini Writer for natural scene generation and an OpenAI Corrector for narrowly scoped continuity and character checks.

The Writer produces a complete candidate turn. Four Corrector audits inspect continuity/reality, character triggers, signature-frequency drift, and ensemble/ownership behavior. If any audit finds a required repair, the runtime deterministically groups the failing audit texts, the Writer revises once, and the Corrector verifies those same requirements. A successful result is committed atomically; a failed generation leaves gameplay state untouched while retaining diagnostic attempts and stages.

## Requirements

- Rust 1.98
- A C toolchain and CMake for bundled SQLite/TLS dependencies
- Gemini API access with explicit context caching and structured output
- OpenAI Responses API access with structured output
- `GEMINI_API_KEY`, `OPENAI_API_KEY`, `NEKOS_WRITER_MODEL`, and `NEKOS_CORRECTOR_MODEL`

## Run

```shell
cp .env.example .env
# Fill both API keys, both model IDs, and NEKOS_PLAYER_CHARACTER.
cargo run --release
```

Secrets in `.env` and runtime data under `.nekos/` are git-ignored. The default database is `.nekos/nekos.sqlite3`; its `-wal` and `-shm` companions belong to the same database.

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
:debug attempts
:canon [replacement text]
:canon load <path>
:quit
```

Input may combine dialogue, actions, and world events. `[...]` denotes a world event, `*...*` a character action or emotion, and attributed text dialogue. Each session has one user-controlled character; the Writer may not emit a new dialogue block for that character.

Scenes are immutable starting contexts. Import one with `:scene load scenes/la-soleil-noon.toml`, then use `:new la-soleil-noon`. The bundled post-Vol. 4 character guide is shared by Writer and Corrector; `:canon` remains available for session-specific supplemental facts.

The Writer returns `elapsed_minutes` and narrative. The runtime mechanically advances the RFC 3339 world clock. Suggested user inputs are optional and disabled in the bundled `prompts.toml`; enabling `writer.options_enabled` changes both the request instruction and structured-output schema.

## Caching

Gemini explicit caching is mandatory. The cached prefix contains Writer instructions, player and session-specific supplemental facts, immutable scene context, and committed transcript through a rolling anchor. The dynamic tail contains later transcript, current time, and current input; revisions add only the draft and repair instruction. Cache TTL is renewed near expiry, and the anchor rolls when the uncached transcript tail crosses the token threshold. Cache API failure fails the turn rather than silently paying for an uncached request.

OpenAI requests use a stable prompt cache key. The first audit runs before the other three so it can warm provider-side caching; the remaining audits run concurrently.

## Diagnostics and live evaluation

`:debug attempts` prints successful and failed generation attempts together with every completed stage and token usage. Failed attempts never advance transcript or time.

The two paid live tests are independent. Run the end-to-end Writer/Corrector test with an isolated temporary database:

```shell
cargo test --test live_api live_corrector_writer_turn -- --ignored --nocapture
```

Run only the OpenAI cross-stage prompt-cache check with:

```shell
cargo test --test live_api live_corrector_reuses_cache_between_audit_and_verification -- --ignored --nocapture
```

Set `NEKOS_EVAL_INPUT` to replace its default sample. The harness reads the same `.env` and `prompts.toml` as the CLI and prints stage-level usage without printing credentials.

## Verify

```shell
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
```
