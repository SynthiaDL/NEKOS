# Experiment and replay tools

Run from the repository root:

```sh
NEKOS_CONFIG=runtime.toml cargo run -p nekos-tools --bin TOOL -- ARGS
```

The root package is the workspace default. Ordinary `cargo build` and `cargo test`
exclude these experiment executables. To compile and test everything offline:

```sh
cargo test --workspace --all-targets
cargo clippy --workspace --all-targets
```

Calls use account/API quota when an executable is invoked in its call mode. No tool
opens the gameplay database. Process-backed experiments keep their backend sessions
in their output directory. Export-only paths do not start a model process.

Model-call tools require an explicit `NEKOS_CONFIG` pointing to a complete runtime
file. Production replay uses the selected function's settings. Backend/model
comparison tools keep their explicit experiment overrides; network addresses,
credentials, binaries, retry and rotation settings come from the declared
`llm_backends.<backend>` settings. Explicitly enable the backend selected for an
experiment; selecting a disabled backend fails. Each HTTP backend has its own
`max_attempts`. Logging uses `logging.filter`. Backend changes do not translate incompatible model options.
Export-only Persona and Drama take an explicit `--config` prompt file; Writer and
opening-pair exports use the runtime file and start no backend. The Claude latency
experiment requires Claude Code to be selected for each audited function.
No executable automatically imports `.env`.

## Entrypoints

| Binary | Arguments | Purpose |
| --- | --- | --- |
| `structured_probe` | `--backend … --model … --effort … --thinking backend\|enabled\|disabled --max-output-tokens N --instructions FILE --input FILE --schema FILE --output FILE` | Execute an explicit frozen request; optional `--developer-instructions FILE`. |
| `planner_latency_probe` | `--fixture FILE --output-dir DIR --component drama_events --backend codex --model … --effort … --repeats 3` | Current typed recognition tasks and semantic validation. `--request-file FILE` replays archived instructions/input/schema; `--continuous` appends controlled history. |
| `persona_probe` | `--fixture FILE --output-dir DIR --config FILE [--result FILE]` | Export the current **Persona** task. Optional structured-probe result is validated offline. No model call. |
| `drama_probe` | `--phase opening\|setups\|payoff --input FILE --output FILE --config FILE` | Export a creative request through the production builder. `--call` invokes a model and adds output validation. |
| `opening_latency_probe` | `DIR REPEATS CONCURRENCY [--model MODEL] [--export-only]` | Paired one/five-candidate experiment, alternating order. Export mode writes both requests without a call. |
| `corrector_backend_probe` | `DIR deepseek\|codex\|claude MODEL EFFORT LABEL PARALLEL_SESSIONS` | Full-context audit lanes run concurrently; attempts within a session run in order. Results live under `DIR/runs/LABEL`. |
| `corrector_latency_probe` | `DIR` | Three rounds of Claude full/sliding audits, native-session reuse, per-lane metrics; independent Voice recognition is outside this audit-only experiment. |
| `stable_character_probe` | `DIR REPEAT FIXTURE…` | A/B prompt comparisons on one selected audit, using the production history and voice input builder. |
| `writer_draft_probe` | `DIR VARIANT REPEAT FIXTURE… [--export-only]` | Writer first drafts or revisions with production world projection, feedback filtering, expression draws and committed native history. |
| `balance_recognition_probe` | `--context FILE --catalog FILE --output FILE [--turns N]` | Reclassify frozen committed speech with a selected catalog. Input is `ContextDraft` JSON, not a database path. |
| `brief_dump` | JSONL on stdin | Emit `{key,directions:[{actor,facet,new}]}` from `{key,turn,world}`. Incompatible or malformed snapshots fail with a line number. |

The two Corrector performance entrypoints share production request construction.
They retain distinct datasets and schedules: ordered-session backend comparisons
versus three rounds across all audit lanes on one frozen candidate. These measure
isolated calls; they do not execute workflow revision/retry/commit decisions.

## Artifact lifetime

Write experiment directories and output files under local `worklog/`, for example
`worklog/2026-10-20-persona/`. This directory is ignored by Git; raw responses,
measurements, prompt variants and temporary conclusions need no ongoing upkeep.
Reusable regression fixtures belong in the test/tool fixture locations. When a
result changes the maintained design, distill the decision and necessary evidence
into the relevant [documentation](../docs/README.md) in the same change. Maintained
documents must not require a local experiment directory to be understandable.

## Artifacts and variants

Current business replay requires v16 world snapshots and the current typed response
contracts. Use `structured_probe` for exact historical wire requests; its results do
not by themselves establish current business validity.

`persona_probe` takes `{scene, foreground, turns:[{user,narrative}]}`.
`drama_probe` takes the phase payload: player, foreground, committed turns and task
(direction for opening, closed events for setups, hook for payoff). Opening latency
reads `DIR/latency-cases.json`: `[{key,input:<opening payload>}]`. Candidate count is
a configuration value; the tool never edits production prompt sentences.

Writer fixtures are `fixture-NAME.json`, with `root_session_id`, `session`, `transcript`, `current_time`,
`scene_context`, `character_canon`, `current_input`, `world` and `background`.
`writer-history.json` maps committed turn IDs to native `ModelContent` responses.
Supported `variant-VARIANT` files:

- `.instructions.txt`: override the complete Writer instructions; a separate prompt
  config can also supply a different shared guide.
- `.world.json`: typed world snapshot override; the fixture's background update remains explicit.
- `.history.json`: native committed-history override.
- `.append.txt`, `-NAME.append.txt`, `-NAME-RUN.append.txt`: explicit experiment controls.
- `.options`, `.no-reminder`, `.per-run`: enable options, omit the reminder, or require per-run controls.
- `.revise.json`: `{draft_variant,repair}`. Revisions require the earlier run's native
  `context`, saved by the current tool. No plain-text approximation of native replies.

Writer `--export-only` writes `request-VARIANT-NAME-RUN.json` without opening a backend
session database or calling a model. It also supports revision export from a native draft artifact.
Writer results include validation, native response context, model, backend and usage.
A/B controls change explicit inputs; they do not patch serialized world briefs.
`root_session_id` pins expression draws to the same root boundary used by production,
including when the frozen session is a fork.

Corrector latency reads `fixture-draft.json`. Single-audit comparisons read
`fixture-NAME.json`; both use the context fields above plus `state` and `draft`.
Backend comparisons read `fixtures/*.json` with those fields plus
`attempt:{id,linked_turn_id}`. All three use production world/rejection projections.

For single-audit comparisons:

- `PROBE_AUDIT`: required selected audit name.
- `PROBE_VARIANT`: required output label.
- `PROBE_INSTRUCTIONS`: file replacing the full Corrector instructions.
- `PROBE_APPEND`: file appended to the selected audit question.
- `PROBE_REPAIR_RULE`: file appended to the Corrector instructions, without a magic-text anchor.

`NEKOS_PROMPT_CONFIG` selects a prompt config for backend comparisons. Other export tools
use `prompts.toml` unless they expose `--config`; production replay tools use the
prompt file selected by `NEKOS_CONFIG`. Provider binaries/models use the
existing `NEKOS_*` settings where supported by each entrypoint.

## Removed experiments

`audit_ownership_probe`, `conditional_probe`, `naming_edit_probe`,
`options_request_probe`, `stance_gate_probe` and `writer_revision_probe` were retired.
Their source and historical hypotheses remain in Git; there are no forwarding aliases.
`characterization_probe` was renamed to `persona_probe` to match its actual task.

The three offline CLI peers live in `tests/support/bin/`, registered by the root
package for `CARGO_BIN_EXE_*`. They are test fixtures, not experiment tools.

Designer probe 的输入在文件边界解码为 `DesignerInput`，阶段与 Opening/Setups/Payoff 任务类型须一致。语义校验直接使用该输入及明确候选数，不再从已渲染请求恢复约束；额外参考字段可以作为不透明 JSON 透传，但不能选择任务、候选数或接受条件。导出仍产生通用 JSON artifact；实际模型调用继续需要显式 opt-in。
