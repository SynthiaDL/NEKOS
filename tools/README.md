# Experiment and replay tools

Rust source size: run `python3 tools/count_rust.py` (Python standard library and
Git only). It counts tracked and unignored untracked `.rs` files in the working
tree, grouped by top-level directory, excluding deleted files and symlinks.
Totals include tests and comments; nonblank lines are not a comment-free code
count. Ignored build outputs and `worklog/` are excluded.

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
opens the gameplay database except `db_audit`, which opens it strictly read-only
(`SQLITE_OPEN_READ_ONLY`) and never writes or auto-migrates. Process-backed experiments keep their backend sessions
in their output directory. Export-only paths do not start a model process.

Model-call tools require an explicit `NEKOS_CONFIG` pointing to a complete runtime
file. Production replay uses the selected function's settings. Backend/model
comparison tools keep their explicit experiment overrides; network addresses,
credentials, binaries, retry and rotation settings come from the declared
`llm_backends.<backend>` settings. Explicitly enable the backend selected for an
experiment; selecting a disabled backend fails. Each HTTP backend has its own
`max_attempts`. Logging uses `logging.filter`. Backend changes do not translate incompatible model options.
Export-only Persona and Drama take an explicit `--config` planning file and load only
planning/Drama settings through the planning component's own loaders. Review backend
comparisons load only `ReviewConfig` from their selected review file. These loaders
require only their owning component's complete file schema and do not parse other component files.
Writer and comedy-pair exports use the runtime file and start no backend. The Claude latency
experiment requires Claude Code to be selected for each audited function.
No executable automatically imports `.env`.

Replay tools prepare an unchanged enabled function directly from the checked startup
configuration with `prepare_selected_client`; they reuse its validation proof and
construct only the selected transport. Explicit backend/model/effort overrides use
`prepare_client` to validate the edited binding before transport construction.
Final request options remain subject to inference and backend call validation.

## Entrypoints

| Binary | Arguments | Purpose |
| --- | --- | --- |
| `structured_probe` | `--backend … --model … --thinking backend\|enabled\|disabled [--effort …] [--provider …] [--max-output-tokens N\|unlimited] --instructions FILE --input FILE --schema FILE --output FILE` | Execute an explicit frozen request; backend-specific options follow current runtime config rules, optional `--developer-instructions FILE`. |
| `planner_latency_probe` | `--fixture FILE --output-dir DIR --component drama_events --backend codex --model … --effort … --repeats 3` | Current typed recognition tasks and semantic validation. `--request-file FILE` replays archived instructions/input/schema; `--continuous` appends controlled history. |
| `persona_probe` | `--fixture FILE --output-dir DIR --config FILE [--result FILE]` | Export the current **Persona** task. Optional structured-probe result is validated offline. No model call. |
| `drama_probe` | `--phase comedy\|setups\|payoff --input FILE --output FILE --config FILE` | Export an isolated creative request using production prompts, schemas and candidate validation. `--call` invokes a model and adds output validation. |
| `comedy_latency_probe` | `DIR REPEATS CONCURRENCY [--model MODEL] [--export-only]` | Paired one/five-candidate experiment, alternating order. Export mode writes both requests without a call. |
| `corrector_backend_probe` | `DIR deepseek\|codex\|claude MODEL EFFORT LABEL PARALLEL_SESSIONS` | Full-context audit lanes run concurrently; attempts within a session run in order. Results live under `DIR/runs/LABEL`. |
| `corrector_latency_probe` | `DIR` | Three rounds of Claude full/sliding audits, native-session reuse, per-lane metrics; configured expression task recognition is outside this audit-only experiment. |
| `stable_character_probe` | `DIR REPEAT FIXTURE… [--export-only]` | A/B prompt comparisons on one selected audit, using the production per-audit history and request builder. |
| `writer_draft_probe` | `DIR VARIANT REPEAT FIXTURE… [--export-only]` | Writer first drafts or revisions with production world projection, feedback filtering and committed native history. |
| `expression_task_probe` | `--context FILE --narrative FILE --input TEXT --task ID --output FILE [--world FILE]` | Replay a configured expression task on frozen StoryContext JSON and candidate text using production request/validation. Requires a world text file when context.world=review; no gameplay DB access. Makes a real model call. |
| `brief_dump` | JSONL on stdin | Emit `{key,directions:[{actor,facet,new}]}` from `{key,turn,world}`. Incompatible or malformed snapshots fail with a line number. |
| `evidence` | `list \| show \| upsert-source \| check` | Zero-config inspection, excerpt extraction and hygiene validation for characterization evidence. |
| `db_audit` | `--db PATH [--json] [--backend NAME] [--session ID] [--since VALUE] [--turn-inputs [--turn N]]` | Standalone offline read-only (`SQLITE_OPEN_READ_ONLY`) audit of a gameplay SQLite DB for cache, prompt, CLI version, session stability anomalies, and per-turn component input/visibility profiling. |

`db_audit` is the sole tool permitted to open a gameplay SQLite database, strictly under `SQLITE_OPEN_READ_ONLY` (it never creates, writes, or auto-migrates the DB and makes no model calls):
- Flags: `--db` (path to the gameplay SQLite file), `--json` (machine-readable JSON report), `--backend` (filter by backend), `--session` (filter by session ID), `--since` (filter records from a time threshold), and `--turn-inputs [--turn N]` (inspect per-stage dynamic input sizes, embedded world fields, `visible_changes` / `bg_actors` / `proposal_catalog` visibility, and bloat/asymmetry warnings for a completed turn).
- Anomaly categories: (1) cache usage, (2) system prompt bloat / version drift, (3) CLI version audit, and (4) session stability.
- Exit code: `0` when clean (no anomalies/warnings found), `1` when any anomaly or turn-input warning is detected.

`evidence` provides zero-config, sub-second inspection and maintenance for `docs/reference/characterization-evidence.json`:
- `evidence list [--character 角色 | --query 关键词]`: list matching candidate, facet, guide, and source IDs with 1-line summaries and line ranges in the evidence JSON file.
- `evidence show <id>... [--with-sources]`: inspect specified entries and optionally expand referenced source excerpts.
- `evidence upsert-source --id <id> --file <tsv> --lines <range/list> --topic <text>`: auto-detect TSV columns (including Vol.3 without `Voice`), extract lines, compute file SHA-256, and format into the evidence catalog.
- `evidence check`: run one structural, source-reference, production-catalog and citation check for all documents registered in `EVIDENCE_MARKDOWN_PATHS`, plus line-by-line TSV speaker/text/sha256 alignment when `raw_transcripts/` exists. Repeat `--markdown-path FILE` to replace the complete citation input list; explicitly selected missing files fail. It does not prove semantic support or per-sentence prompt coverage. Daily edits follow [the character-policy workflow](../docs/authoring/characters.md#原作证据查询与日常编辑流程); current interpretations live only in the evidence JSON.


`planner_latency_probe --component drama_characterizations` 显式构造隔离的完整 offered-pool 请求，复用生产快照渲染和候选 ID 校验；它不运行选角或应用角色化结果。生产 workflow 只在实际选角收窄后渲染和接受该功能。

`planner_latency_probe --component relationships` 使用独立关系识别的配置、窗口和 schema，验证机会候选及新正文实现批次；它不执行普通选角后的独立概率抽取，也不提交计数或关系取向。该调用可在普通 Drama 关闭时使用，仍须显式提供模型与 backend。

The two Review performance entrypoints (`corrector_backend_probe` and `corrector_latency_probe`) share production request construction.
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

Current business replay fixtures require current planning snapshots and typed response
contracts. Historical persistent data must first be upgraded with `nekos-storage-migrate`;
gameplay and tool loading accept only the current format. Raw typed tool fixtures must be
exported in the current shape. Use `structured_probe` for exact historical wire requests; its results do
not by themselves establish current business validity.

`persona_probe` takes `{scene, foreground, turns:[{user,narrative}]}`.
`drama_probe` takes the phase payload: player, foreground, committed turns and task
(direction_id and hit selections for comedy, closed events for setups, hook for payoff). Comedy latency
reads `DIR/latency-cases.json`: `[{key,input:<comedy payload>}]`. Candidate count is
a configuration value; the tool never edits production prompt sentences.

Writer fixtures are `fixture-NAME.json`, with `session`, `transcript`, `current_time`,
`scene_context`, `current_input`, `world` and `background`.
`writer-history.json` maps committed turn IDs to native `ModelContent` responses.
Supported `variant-VARIANT` files:

- `.instructions.txt`: override the complete Writer instructions; a separate prompt
  config can also supply a different shared guide.
- `.world.json`: typed world snapshot override; the fixture's background update remains explicit.
- `.history.json`: native committed-history override.
- `.append.txt`, `-NAME.append.txt`, `-NAME-RUN.append.txt`: explicit experiment controls.
- `.no-reminder`, `.per-run`: omit the reminder or require per-run controls.
- `.revise.json`: `{draft_variant,repair}`. Revisions require the earlier run's native
  `context`, saved by the current tool. No plain-text approximation of native replies.

Writer `--export-only` writes `request-VARIANT-NAME-RUN.json` without opening a backend
session database or calling a model. It also supports revision export from a native draft artifact.
Writer results include validation, native response context, model, backend and usage.
A/B controls change explicit inputs; they do not patch serialized world briefs.
Writer no longer draws independent expression signs; fixtures do not need a root sampling identity.

`corrector_latency_probe` reads `fixture-1.json` through `fixture-3.json`; its per-audit
result records use `id` for the selected audit identity. Single-audit comparisons read
`fixture-NAME.json`; both use the context fields above plus `state` and `draft`.
Backend comparisons read `fixtures/*.json` with those fields plus
`attempt:{id,linked_turn_id}`. All three use production world/rejection projections.

Single-audit `--export-only` writes `request-VARIANT-NAME-RUN.json` using the production audit request builder and schema, including the selected history and current instructions. It opens no database, prepares no transport and makes no model call. Historical supported planning snapshots are decoded by the same component loader used in call mode.

For single-audit comparisons:

- `PROBE_AUDIT`: required audit ID, parsed as `AuditId` and matched against review configuration and runtime bindings.
- `PROBE_VARIANT`: required output label.
- `PROBE_INSTRUCTIONS`: file replacing the full Review audit instructions.
- `PROBE_APPEND`: file appended to the selected audit instructions.
- `PROBE_REPAIR_RULE`: file appended to the Review audit instructions, without a magic-text anchor.

`NEKOS_REVIEW_CONFIG` is required for backend comparisons and selects the complete review file.
The tool loads this path itself; startup data keeps no review source path.
For DeepSeek comparisons, setting `NEKOS_CLAIM_LEDGER` enables the tool-owned claim
ledger schema and logging. This experiment reuses production audit schema/decoding
and configured inference options. All providers use the task-selected audit contract; continuity requires a non-null unsigned integer `elapsed_minutes`, while other audits omit that field. The extended schema validates `claims` before production wire decoding accepts the permitted extension. The production Review component has no experiment switch. Other export tools
use `planning.toml` for Persona/Drama `--config`; production replay tools use the
component files referenced by the runtime selected by `NEKOS_CONFIG`. Provider binaries,
network endpoints, retry budgets and credential sources come from `llm_backends.<backend>`
in the selected runtime configuration, while experiment model/effort overrides use each
entrypoint's explicit CLI arguments.

## Removed experiments

`audit_ownership_probe`, `conditional_probe`, `naming_edit_probe`,
`options_request_probe`, `stance_gate_probe` and `writer_revision_probe` were retired.
Their source and historical hypotheses remain in Git; there are no forwarding aliases.
`characterization_probe` was renamed to `persona_probe` to match its actual task.

The three offline CLI peers live in the dedicated `test-fakes/` (`nekos-test-fakes`)
workspace crate and are provisioned via `FakeCliFixture` with typed sidecar
control files. They are test fixtures, not experiment tools.

Designer probe 的输入在工具文件边界解码为 `tools::designer::DesignerInput`，阶段与 Comedy/Setups/Payoff 任务类型须一致。语义校验直接使用该输入及明确候选数，不再从已渲染请求恢复约束；额外参考字段可以作为不透明 JSON 透传，但不能选择任务、候选数或接受条件。隔离请求封装与结果报告也属于 `tools::designer`，候选约束与接受规则调用生产 `components::planning::designer`，不参与生产输入选择。导出仍产生通用 JSON artifact；实际模型调用继续需要显式 opt-in。

隔离 Designer 的输入在 `DesignerInput::check` 后按 Comedy、Payoff 或 Setups 分别携带任务与接受参数，`designer_request` 只接收该已检查输入，避免独立传入互相矛盾的 phase 和 payload。Comedy 输入使用明确的 direction_id 与命中 selections；不从旧方向快照猜测命中集合。

工具修改同一功能的 backend/model/effort 时，通过完整客户端配置边界重新解码和检查；显式保留该功能的 thinking 与输出上限，新 backend 不支持这些已配置值时失败，不静默删除选项或沿用另一功能的设置。

隔离 Designer 输入直接保留私有输入字段；反序列化只产生未检查的任务状态，`check(phase)` 后才提供输入 getter 和阶段约束。额外参考字段继续原样透传，外部 `phase`/`candidate_count` 元数据仍由显式实验参数决定；状态标签不写入 artifact。

Payoff exports and validation use production `Openings::schema(candidate_count)`: `candidate_count` is an upper bound, accepting zero through the configured limit. Partial batches are valid; excessive batches fail before selection. No padding or truncation is performed.
