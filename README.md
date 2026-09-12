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
:debug context
:debug history
:debug attempts
:debug attempt [latest|id]
:canon [replacement text]
:canon load <path>
:quit
```

Input may combine dialogue, actions, and world events. `[...]` denotes a world event, `*...*` a character action or emotion, and attributed text dialogue. Each session has one user-controlled character; the Writer may not emit a new dialogue block for that character.

Scenes are immutable starting contexts. `:scene list` shows both imported scenes and TOML files available under `scenes/`. Import one explicitly with `:scene load scenes/la-soleil-noon.toml`, or use `:new la-soleil-noon` to import a matching bundled file automatically before creating the session. Command errors are reported inside the REPL and return to the prompt so the user can correct the input. The bundled post-Vol. 4 character guide is shared by Writer and Corrector; `:canon` remains available for session-specific supplemental facts.

The Writer returns `elapsed_minutes` and narrative. The runtime mechanically advances the RFC 3339 world clock. Suggested user inputs are optional and disabled in the bundled `prompts.toml`; enabling `writer.options_enabled` changes both the request instruction and structured-output schema.

## Caching

Gemini explicit caching is mandatory. The cached prefix contains Writer instructions, player and session-specific supplemental facts, immutable scene context, and committed transcript through a rolling anchor. The dynamic tail contains later transcript, current time, and current input; revisions add only the draft and repair instruction. Cache TTL is renewed near expiry, and the anchor rolls when the uncached transcript tail crosses the token threshold. Cache API failure fails the turn rather than silently paying for an uncached request.

OpenAI requests use a stable prompt cache key and three explicit breakpoints: one after the player/canon/immutable Scene prefix, one after transcript through the Writer cache anchor, and one after the current transcript tail, user input, and Writer candidate. All four audits run concurrently to minimize latency. The current-turn breakpoint is therefore primarily reusable by verification, while the earlier two preserve cache reuse across turns and anchor changes.

Corrector audits may set `full_context = true`. Other audits receive only the latest `corrector.sliding_window_turns` committed turns plus the current input and candidate; the bundled configuration defaults this window to five turns. Continuity/reality uses full history, while character trigger, signature frequency, and ensemble ownership use the sliding window. Verification retains full history because it may need to validate a continuity repair.

## Diagnostics and live evaluation

Runtime logs and interactive diagnostics serve different purposes. At the default `INFO` level, NEKOS reports turn lifecycle milestones (Writer, each Corrector audit, the parallel-audit wall time, revision/verification, commit or failure) without printing prompts or generated prose. Model-stage entries include wall-clock duration, request attempts, retry wait, and token/cache usage; Writer entries call in-world time advancement `story_elapsed_minutes` to distinguish it from API latency. `RUST_LOG=nekos=debug` additionally reports persisted stage details and Corrector decisions.

`:debug state` prints a compact session and context-size summary. `:debug context` prints the complete effective character canon, scene context, and committed transcript. `:debug attempts` lists the latest generation attempts with aggregate token usage, including the provider-reported split between visible output and hidden reasoning; `:debug attempt latest` or `:debug attempt <id-prefix>` prints one attempt's stage outputs, per-call timing/retry metrics, and usage in a readable form. Failed attempts never advance transcript or time. Historical stages written before this split was introduced report zero for both new detail fields because that information was not retained.

The two paid live tests are independent. Run the end-to-end Writer/Corrector test with an isolated temporary database:

```shell
cargo test --test live_api live_corrector_writer_turn -- --ignored --nocapture
```

Run only the OpenAI cross-stage prompt-cache check with:

```shell
cargo test --test live_api live_corrector_reuses_cache_between_audit_and_verification -- --ignored --nocapture
```

Set `NEKOS_EVAL_INPUT` to replace its default sample. The harness reads the same `.env` and `prompts.toml` as the CLI and prints stage-level usage without printing credentials.

To route only Gemini traffic through a different egress IP, set `NEKOS_GEMINI_PROXY` to an HTTP(S) proxy URL or a SOCKS URL such as `socks5h://127.0.0.1:1080`. Writer generation, Gemini token counting, and Gemini explicit-cache calls use this proxy; OpenAI Corrector calls remain direct. Prefer `socks5h://` when using SOCKS so DNS resolution also occurs through the proxy. Proxy URLs may contain credentials, so keep them in `.env` rather than command history.

On a DigitalOcean Droplet with an assigned Reserved IPv4, Gemini can use that egress without changing the machine's default route. Set `NEKOS_GEMINI_BIND_ADDRESS` to the Droplet's anchor IPv4 address (not the public Reserved IP), for example `10.17.0.5`. DigitalOcean translates traffic sourced from the anchor address to the assigned Reserved IP. This setting applies only to Gemini requests and can be combined with, though normally used instead of, `NEKOS_GEMINI_PROXY`.

## Verify

```shell
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
```
