# v16 runtime and LLM call boundaries

NEKOS supports configuration version 16 only. Create a new session with `:new`; older sessions are preserved, not inferred or migrated. `[planner]` retains sparse background endpoint authorship. Drama now separates realization profiles, actual events and optional setups/payoffs; there is no sequence outline or per-beat script.

The runtime has three stages:

1. `plan_world`: obtain one background endpoint and drama assessment, validate locally and save accepted preparation for replay. Then make independent creative calls only when needed: batched setups for newly closed actual events; an event opening for an event-level allocation; or a priority payoff. Each call has a deadline and at most two protocol repairs. State remains tentative.
2. `generate_reviewed`: select complete logical Writer history, generate a draft, run specialist audits, revise and verify. The continuity audit supplies elapsed time from the settled endpoint.
3. `run_attempt` commits the final narrative, world snapshot, usage and request identity together. Writer or audit failure cannot advance world state. Forks inherit the committed boundary.

## Internal module boundaries

`nekos::orchestrator::Orchestrator` remains the public runtime facade. Its implementation now lives in `src/orchestrator/`; public constructors, builder methods, `run_turn`, `planner_enabled` and `storage` keep their existing signatures. Business components borrow configured clients and selected context. The review workflow schedules them; only the outer turn lifecycle commits gameplay.

| Module | Responsibility |
| --- | --- |
| `orchestrator/mod.rs` | Request idempotency, business attempt lifecycle, turn timing, final gameplay commit and generic inference lifecycle notifications. |
| `orchestrator/planning.rs` and `planning/creative.rs` | `PlanningPipeline`: typed client assignment, task dependencies, concurrent collection, deadlines and durable diagnostics. Its `PlannedWorld` result is tentative. |
| `components/planning/` and `background_planner/recognition.rs` | Typed task/result contracts, component protocol correction and preparation replay, recognition validation/assembly, draw-scoped characterization, creative task construction, candidate selection and tentative state application. |
| `orchestrator/review.rs` and `review/` | `ReviewPipeline<W, C>`: stage order, concurrent collection, diagnostic persistence and the three-round revision policy. It returns an accepted draft and native response without committing gameplay. |
| `components/review/` | Writing, specialist auditing, Balance recognition, verification, proposal feedback and acceptance rules. Components select their inputs, construct model requests and interpret results. `writer_context.rs` rebuilds selected native history and strips earlier-attempt signatures. |
| `orchestrator/trace.rs` | `AttemptTrace`: stage sequence, durable diagnostics and per-model usage. Model recording persists one stage and adds one usage entry; diagnostic events always have zero usage and do not add entries. Preparation replays keep zero usage. A failed write advances neither the sequence nor accounting. |

Parallel calls still return through their existing collection paths before recording. Recognition and creative work retain their existing repair/deadline behavior; audit diagnostics are persisted as each result arrives. There is no shared mutable trace inside concurrent model calls. Only the facade invokes gameplay commit and notifies inference of commit/failure/cancellation. After each Writer revision, repair verification and reality/continuity auditing run concurrently over that same revision in separate lanes. Both must pass before commit, and the continuity audit supplies the final elapsed time. Both successful outputs are recorded before a sibling error propagates. This adds a continuity call on revisions whose verification fails, trading those extra calls for a shorter successful verification path.

`nekos::storage::Storage` shares one SQLite connection across clones. Its core
in `src/storage/` stores branch/session metadata, versioned opaque documents,
attempt diagnostics, prepared results and physical backend state. It imports no
world, Drama, Balance, scene-file or role-adapter types. `contracts/persistence.rs`
defines `Boundary`, `Document`, `CommitBatch`, `CommitReceipt` and the small
`CommitStore` port; usage accounting is in `contracts/usage.rs`.

`src/repository/` owns business codecs, v16 validation, scene-file validation,
default worlds, narrative projections and Balance cache definitions. Existing
`Storage::world_state`, `commit_turn`, `transcript` and similar convenience methods
remain available as business-side inherent adapters. They contain no SQL. New
workflows can add documents through `commit_turn_with_documents`, or use
`CommitStore` directly, without adding business methods to SQLite.

A commit batch atomically stores all component documents, checks the expected head
and context revision, advances the branch and marks its attempt completed.
Duplicate requests return the original receipt without replacing documents.
Document reads use an explicit `Boundary`: historical reads cannot see newer or
sibling commits. Sparse updates inherit only along the selected parent chain;
tombstones stop inheritance. Initial documents are copied when making an empty
fork. Recomputable derived caches remain separate from committed state.

The review facade delegates scheduling to `review/draft.rs`, `review/audit.rs`,
`review/revision.rs` and `review/verification.rs`. Business operations live in
`components/review/`: `Writing`, `Auditing`, `BalanceRecognition` and `Verification`
borrow only their own client/configuration. They do not import the orchestrator or
`AttemptTrace`, and do not advance the gameplay head. The workflow records returned
outputs, including successful parallel siblings when another call fails.
`ReviewTurn` pins the selected committed context; `ReviewFeedback` owns tentative
proposal changes independently of `PlannedWorld`. `RepairRequirements` retains
findings, adjustment scope, notes and proposal rejections as data. `RevisionState`
retains the current candidate and verification feedback; it renders model text only
when asked and applies the domain acceptance rule. Both verification and continuity
must pass; continuity supplies authoritative elapsed time. The workflow owns the
number of revision rounds and the decision to stop after exhaustion.

## Workflow and business control flow

Control flow exists in both layers. Workflows decide which capabilities to run,
their dependencies, parallelism, business retry budget and atomic commit boundary.
Business components decide how to fulfill one capability: history selection,
prompts, schema, output interpretation, local rules and acceptance invariants.
A workflow may choose whether to retry a rejected revision; it must not redefine
what makes that revision valid. Protocol correction of malformed proposal feedback
is internal to the component and does not create a new gameplay attempt, repeat
random draws or consume a business revision round. Transport retries remain in
inference. No DSL, template execution engine or universal Step trait is required.

### Explicit semantics instead of string conventions

Strings carry content and labels. Meaning that affects program behavior must have
an explicit representation in an input, output or enum. In particular:

- A task kind selects its response contract; a lane identifies inference history
  and diagnostics. Renaming a lane must not change a component's schema.
- A finding declares `Required` or `AuthorizedAdjustment`. A display/source name
  must not determine whether its repair is checked during final verification.
- Continuity evidence supplies elapsed time. Its position in an audit list must
  not grant that authority. Configuration order can change without changing this
  rule, and continuity lookup rejects missing or duplicate tasks.
- Keep business data until all program decisions are complete. Render prompts at
  component call boundaries; do not parse prompts or scan their text to reconstruct
  business state. JSON is appropriate at external protocol/storage/diagnostic
  boundaries, not as a replacement for internal domain contracts.
- Separate capabilities that happen to share a model. Balance recognition has a
  recognition result and a dedicated business adapter method; it does not return an
  audit decision to the workflow or require changes to provider transports.

The current v16 TOML names are decoded into `AuditTask` once by `AuditPrompt`'s
configuration deserializer. In-memory prompt construction supplies the task
explicitly. Names remain labels after decoding. All production code, test clients
and probes call `audit_task` with an explicit task and `LogicalContext`;
verification calls `verify_context`, and speech recognition calls
`recognize_balance` with its own result type. `WriterClient` takes a complete
`LogicalContext` through `write_context`. There are no split-context role methods,
lane-to-task adapters or fallback interfaces. An implementation must handle the
typed audit and verification contracts directly; clients without Balance support
return an explicit unsupported-capability error.

During review, treat a name-dependent branch, positional capability selection or
re-parsing of rendered text as a missing contract to investigate. Do not replace
arbitrary text with enums mechanically: introduce types where they make a business
choice or invariant explicit. Regression tests should vary labels, order and lanes
independently of task semantics.

### Planning task and result boundaries

`PlanningTask` explicitly selects a capability; its `PlanningRole` selects a client
assignment in the workflow. Background, Persona, Assessment, Planner and Designer
assignments keep their existing fallbacks. Coupling and creative generation require
an independent Designer. A request name remains a label and cache identity input;
renaming it does not select a different client, decoder or validator.

Components construct `PlanningRequest` with the exact selected committed turn
sequences before rendering the request. Binding maps those sequences to the pinned
context's turn IDs and rejects missing or duplicate selections. Workflow code does
not scan JSON prompt text to discover its history authority. The generic inference
layer still projects fixed/history fields when rendering a logical snapshot.

`RecognitionResult` has distinct Persona, Interaction, Events, Metrics,
Characterizations and Coupling variants. Per-component validation uses typed
neutral placeholders on a disposable preview. Final assembly requires Persona,
Interaction and Events when Drama is enabled, rejects duplicate components, and
atomically applies the batch to a cloned planner. It does not merge arbitrary JSON
object keys. Missing components cannot silently inherit another task's defaults.
Production, tests and probes use `recognition_tasks` and `validate_recognition`
with typed results. The replay probe decodes its CLI component choice into an enum
at the argument boundary. No name-based request or validation compatibility
facades remain. The schema/JSON projection and prompt-section extraction inside
`BackgroundPlanner` remain model-boundary code, preserving v16 wire payloads and
sampling seeds.

`CharacterizationTemplate` captures the offered domain candidates from the
committed context before casting. It narrows them against actual drawn selections,
then renders the narrowed request and validates unique verdict IDs. It never
reconstructs candidate identity from model-facing JSON fields in the workflow.

`CreativePlanning` owns a tentative Drama state, task payloads, casting constraints,
seed, selected opening and lifecycle changes. Setup and opening generation can run
concurrently; their validation does not mutate this state. The component filters
eligible candidates, draws once, constructs optional review/revision tasks and
requires revisions to preserve the selected actors. New-direction blocking comes
from the accepted assessment, never from diagnostic trace JSON. Only after all
required calls succeed does it return its tentative changes to the planner.

`PreparedCall` is a component-local helper for the existing preparation protocol:
original request identities, per-component schema/semantic validation, two protocol
repairs, cache writes and creative call timeouts. `CallEvent` distinguishes model
output, prepared replay and validation failure explicitly. The workflow persists
these diagnostics and usage; a name ending in `_replay` cannot change its source or
billing treatment. Successful siblings and completed protocol-call diagnostics are
retained before a failure propagates. Preparations remain outside authoritative
world commits, so a Writer failure can reuse them without advancing gameplay.

Planning passes `WorldInputs` (background endpoint and timing data) to review.
Proposal feedback updates tentative state before Writer and Corrector views are
rendered; no workflow reparses rendered prompt lines to find JSON payloads.

`drama.rs` defines the current public domain types. Its state
operations live in `drama/validate.rs`, `casting.rs`, `lifecycle.rs`, `schedule.rs`,
`advance.rs` and `brief.rs`. Production advancement uses `AdvanceCtx` and a checked
assessment before mutating a cloned state. A failed transition still leaves its
caller unchanged. Draw traces and model-facing briefs are built from typed values;
the stored diagnostic JSON retains its existing format. Public projections return
serializable types; callers serialize only at output boundaries. There are no JSON
brief wrappers or positional advancement entry points. Historical v16 shape conversion
lives exclusively in `world/migrate.rs`, called by `WorldState::decode` before domain
deserialization. Live model results do not pass through this conversion.

Runtime configuration and model results cross validation boundaries once. Mutable
`DramaConfig` is an authoring value; `into_validated` consumes it into an immutable,
shared `ValidatedDramaConfig` bound to the checked character roster. Its serialized
form is identical to the catalog, preserving draw seeds and preparation identities.
`Orchestrator::new` is fallible and freezes the configured catalog during assembly;
`BackgroundPlanner::new` and `AdvanceCtx` require the checked value and cannot accept
an unrelated roster. Editing an authoring value requires another explicit validation.
Per-turn advancement checks changing world/model data, without repeating catalog
validation. Eligibility checks validate IDs and coverage without constructing or
cloning candidate pools; sampling builds pools after those checks.

Prepared planning calls validate the wire schema, then decode directly into the
component's result or prepared state transition. Recognition retains the decoded
`RecognitionResult`. Setup preparation produces a checked hook transition that is
applied once; selected openings own their plan, and only selected-opening objects
can request review or prepare a revision. A prepared revision is accepted without
repeating semantic validation. Empty candidate lists remain explicit domain outcomes.
Voice checks carry their window and the exact configuration that built it together.
Persistent preparation arbitration remains authoritative: a cached winner different
from the current output is decoded and checked against the current component context;
an unchanged winner reuses the already checked result. None of these changes bypass
branch evidence, cross-component consistency or atomic-commit validation.

`cli_transport.rs` shares reference-history synchronization, call preparation,
option validation, session lookup/closure and streaming input writes between
Claude Code and Antigravity. History synchronization is selected by the generic
`ContextKind::History`, for any component. The historical
`NEKOS_WRITER_HISTORY_SYNC` wire marker is retained for compatibility; it does not
select a Writer role or output schema. Each transport owns process startup,
cancellation cleanup, provider events, completion checks, usage interpretation and
rotation policy.

`InferenceClient` executes arbitrary `StructuredRequest` values through the
existing inference runtime. `StructuredClient::complete_native` returns an optional
native receipt for every component; `llm::execute_typed<T>` checks the business
schema and decodes `T` without discarding that receipt or usage. `RoleClient` is a
business adapter over a configured inference client; the CLI chooses the backend
and business audit wire format. Backend modules no longer re-export business role
clients. Existing specialized constructors remain in `role_client` for probes and
library callers.

Logical context/session separation adds `backend_conversations` and `backend_prefix_caches` through `inference-separation-v1`. Existing scene, story, native visible responses, branches and v16 world snapshots remain intact. Old Corrector handles are marked inactive/stale once and retained diagnostically; legacy Writer caches are never consulted by the new cache protocol. Preparation cache format changes to `nekos-preparation-v3-logical-context`, preventing reuse of earlier protocol artifacts.

The experimental `[drama_designer.intervention.activity_coupling]` gate is enabled in `prompts.toml`. `activity_coupling` runs concurrently with background authorship and the enabled recognition components, using the Event Designer client (Gemini by default), before local casting. It sees the current player input and the last intervention window of committed turns, returning only `current_step` and `strong_coupling`. Its independent schema, prompt (`coupling_instructions_file`), repair/cache identity, usage and stage metadata follow the planner component workflow. A failed decision does not commit state; the decision is recomputed on each turn rather than treating an entire activity as permanently coupled.

When strong, both ordinary casting and topology rewire draws use only `verbal_facets` and legal `single_beat` profiles. An empty compatible pool produces no new direction. Recognition and existing directions/events retain the full catalog. All Event Designer calls (opening, setups and payoff) are deferred for that beat; existing facts and hooks are retained for later turns. The Writer receives the current-step decision and must express new facets within that step, without adding another activity or a future wish. Weak steps retain the ordinary pipeline. The initial subset is Chocola sharing, Vanilla humor/preferences, Azuki teasing and Maple preferences; this is an experimental allowlist, not a claim that every use is contextually suitable. Disable the gate with `enabled = false` to restore ordinary casting without a classification call. The client follows `NEKOS_EVENT_DESIGNER_*`; no extra SOL assessment field or serial classification stage is added.

Expression-style draws are currently disabled in `prompts.toml` pending further evaluation. The catalogs and opt-in implementation remain available.

`[writer.expression_styles]` enables local expression draws independently of drama facets, casting, background recognition and omit. Immediately before the Writer draft, each catalogued NPC receives one equal-weight choice from natural, allowed shared styles and dedicated styles. Omit still controls independent speech/action blocks; a sign does not allocate an appearance or require use. Writer forms the reaction from persona and context, then uses the sign only at a compatible local point. No compatibility or participant-selection model call is added. The player character is excluded.

The shared catalog covers the original six cats. Chocola and Vanilla add their dedicated candidates; Azuki, Coconut, Maple and Cinnamon use shared styles only. Fraise has an explicit shared allowlist (`direct`, `repeat`) plus natural; she has no dedicated style yet. Shigure is not included. Paths live in `prompts.toml`; character catalogs may restrict shared styles with `allowed_shared_styles` (absent means all, empty means none). Invalid names, style collisions and unknown shared IDs fail configuration loading.

The `expression_draw` generation stage saves the chosen actor/style specifications for inspection. Seeds use the root session and last committed turn, in a separate per-actor RNG stream; failed attempts and forks from the same boundary reproduce the draw. Revisions retain the original draw in their Writer history. There is no cooldown, weighting, usage feedback or pity mechanism for expression styles in this initial trial, and these draws do not change drama RNG or committed world state. Disable with `[writer.expression_styles] enabled = false`. Restart the runtime after changing configuration/catalog files.

`[corrector.voice_monitor]` currently monitors only Vanilla's technical register. The existing `stable_character` audit classifies the candidate and her last 8 committed speech blocks, with exact quoted evidence. Silence and action-only blocks do not dilute the window; multiple speech blocks in one turn count separately. Ordinary quantities/temperatures, genuine technical explanations, and words such as “更正” alone are not sufficient. Classification is semantic, not a keyword matcher, and does not itself veto this style.

This speech window is independent of the audit's turn-based sliding window. Both the role instructions and provider request headers explicitly allow every supplied speech entry to be classified, even when its turn falls outside the audit's canonical turn-id set. Those entries do not expand the history allowed for other audit checks. Missing classifications, duplicate entries and invalid speech evidence still fail validation; missing-entry errors identify the omitted `(turn, utterance)` pairs.

Runtime sets rejection probability to `min(1, prior_occurrences * rejection_step)` (default step 0.25). The first occurrence has 0% rejection; four prior occurrences reach 100%. An independent deterministic RNG uses the root session and last committed turn, so forks and failed retries at the same boundary retain the draw. Only a technical candidate under a rejecting gate requires revision. The repair preserves the character's feelings, wishes, actions and outcomes while changing the wording; the gate also applies throughout other repairs without rerolling. Final verification treats this repair as soft: its concrete target is supplied as an authorized soft adjustment, not a completion obligation. A leftover phrase never fails verification or forces another round; local wording, attitude or interaction changes authorized by the target must not be rolled back as unrelated edits. The `voice_style_decision` stage records evidence, count, probability, roll and decision. No counters or uncommitted drafts enter history.

The monitor adds data to the existing audit input, not another model call. Classifier instructions remain static so changing history does not invalidate the audit configuration fingerprint. Only the stable-character provider schema includes the optional `voice_style` result; missing required classification or invalid evidence fails the attempt instead of silently allowing the candidate. Restart after changing the monitor configuration.

`[corrector.balance]` extends frequency control to shared categories of every cat-girl (appraisal, dispatch, peer supervision) and supplements listed relation stances (Vanilla → Chocola, Coconut → Azuki); see `docs/voice-stance-balance.md`. Unlike the voice monitor it is a separate `audit:balance` recognition call, run beside the draft (backfilling unlabeled committed turns) and beside the six audits (the candidate). Labels are cached per turn in `derived_documents`, under `nekos.balance/<definitions hash>`. A relation drawn by absence is gated on the draft (`audit:balance_gate`) and, when it lands, the draft is rewritten once with a stance sign that revisions keep. Before the model gate, the existing speech-block parser checks that the drawn actor actually speaks in the draft. Otherwise `balance_gate_skipped` records the local reason, with no replacement draw or signed redraft; mentioning the actor in narration or another speaker's line does not qualify. Suppression repairs are soft in final verification, like the voice monitor.

## Business contract versus transport

`src/llm.rs` defines the provider-independent contract. `StructuredRequest` carries a call name, system and developer instructions, text or ordered text parts, an explicit JSON Schema, and `CallOptions`. Its name labels the output contract; it is not a cache identity or a business-role selector. Ordered parts can hint at cache boundaries; backends without those wire features concatenate the text in order.

`StructuredClient` is implemented directly by `GeminiClient`, `OpenAiClient`, `OpenRouterClient`, `CodexTransport`, `AntigravityTransport` and `ClaudeTransport`. Stateless transports do not require gameplay storage. OpenRouter shares the OpenAI-compatible HTTP request and response implementation; history calls select strict schema output while portable stateless calls retain JSON mode plus local validation. Provider normalization works on a schema copy. `StructuredRequest::decode` checks the original business schema before deserializing.

`ModelOutput<T>` contains value, usage, metrics and unit context. Writer's typed context carries opaque `ModelContent`; Corrector returns business results without native conversation receipts. Native messages retain `role`, `parts`, signatures and other provider fields within an attempt. Previously committed messages lose only thought signatures.

`src/role_client.rs` selects schemas using explicit business tasks, decodes wire results and owns the independent voice-window exception. `components/review/` selects full or sliding audit history and candidate draft; its `writer_context.rs` rebuilds the full Writer history. The orchestrator schedules these operations without constructing prompts or interpreting response fields. Components pass `LogicalContext`, never a native thread ID, cache object name or cache anchor. Business calls use `LogicalContext` directly; production supplies scope metadata.

`src/inference.rs` owns execution and physical-session policy. `LogicalContext` separates fixed reference data, component-selected history and current input, with the actual business session, lane, context revision, parent commit, request and attempt. Component-selected JSON projections preserve the full canonical request in `StructuredRequest.input` for preparation/replay, while rendering fixed fields before selected history and dynamic data. Rebinding a repair preserves every field and rejects changed fixed/history data unless the component rebuilds its context. Backends cannot fetch or widen a story window.

`ManagedClient` binds ordinary structured components to the same execution layer as Writer/Corrector. A physical identity covers backend configuration, model, actual business session, lane, context revision, task instructions/schema/options and fixed context. Process-wide scope locks serialize reuse, including calls through separate manager instances; different lanes run concurrently. Fresh snapshot sessions do not acquire a native-session reuse lock. The generic attempt lease preserves serialization for reusable snapshot backends; it is not a Corrector method.

| Call | Native session policy |
| --- | --- |
| Codex snapshots (ordinary decisions and Corrector) | Reuse per scope; each request explicitly replaces authoritative facts/window. |
| Claude Code snapshots (ordinary decisions and Corrector) | New CLI session and process for every call; remote prefix caching remains possible across sessions. |
| Writer | Reuse only an exact compatible native history prefix; rebuild on rollback, branch, revision or configuration mismatch. |
| HTTP | Existing stateless transmission; provider-native messages and explicit cache boundaries remain intact. |

A Writer repair may reuse same-attempt signatures. After commit, canonical user records differ from the draft input, and signatures are stripped; a prefix mismatch rebuilds from complete committed history. A branch uses its own actual session identity, never its root family's physical handle. No tombstone is treated as strict deletion.

`backend_conversations` records in-flight initialization before sending input, then pending or clean state. Business commit promotes only that attempt's records; duplicate/conflicting attempts, failure and cancellation invalidate handles. Lifecycle notifications also check execution ownership, so two executors using the same backend/model close their own native processes. Cancellation cleanup checks the invocation ID before writing, so it cannot overwrite a newer invocation's record. A process crash leaves in-flight/pending state that forces reconstruction on the next incompatible request. Stable scoped native workspaces allow compatible sessions to resume across manager restarts; a provider-proven missing session before model initialization rebuilds once from the same authority, while failures after accepted input are not replayed. The session manager never queries story tables to reconcile a candidate or invents canonical markers.

Limits remain Codex/Antigravity 256000 and Claude Code 128000. Codex economic rotation reads `NEKOS_CODEX_CACHE_READ_RATIO` / `--codex-cache-read-ratio` (default `0.1`); it is not a shared provider price. Claude fresh snapshots perform no economic rotation; compatible Writer sessions use the physical-input limit. Backend call deadlines include preparation and scope-lock wait. Billing usage and physical last-iteration usage are distinct.

`src/inference_cache.rs` handles Gemini cache creation, renewal, expiry and inline fallback over the already complete logical Writer history. It can send a cached prefix plus native tail without changing logical content, and retains same-attempt native fields. Local preparation caches, remote prefix caches and native session reuse have separate identities and logs. Claude snapshot fixed data is transported as a labeled system reference block, so changing user/history messages do not prevent reuse of the fixed block; full authoritative history/current input stays in the request body. This transport layout does not change task instructions or select a window.

Logs distinguish logical fingerprints, physical session initialization, new/reuse/rotation/incompatibility/fresh-policy reasons, explicit cache actions, provider cache read/write tokens, physical input size and elapsed time. Default production backends/models are unchanged. See [Claude Code backend](claude-code.md).

Call options override client defaults for one invocation; they never mutate the client. Output token limits must be positive, and explicit disabled thinking cannot accompany a non-`none` reasoning effort. Unsupported explicit options fail before network or process I/O:

| Transport | Thinking toggle | Reasoning effort | Output token limit | Explicit cache key |
| --- | --- | --- | --- | --- |
| Gemini | supported | unsupported | supported | unsupported |
| OpenAI | supported | supported | supported | supported |
| OpenRouter | supported | supported | supported | unsupported |
| Codex / Antigravity / Claude Code | disabling unsupported | supported | unsupported | unsupported |

Gemini's explicit cache objects remain a separate `ExplicitCache` capability. A cache key, cache-boundary hints and a provider-managed cache object are different mechanisms. Provider effort strings retain their backend meaning; there is no claim of equal reasoning budgets across models. HTTP deadlines, transport retries and credentials remain client configuration.

`BackgroundPlanner` owns the endpoint and evidence checks. Up to five requests run concurrently against one committed boundary, followed by an optional characterization check: `background_update` returns `{target_time, foreground, updates, visible}`; `drama_persona` returns `{appearances, eligibility}`; `drama_metrics` returns `{metrics}`; `drama_characterizations` returns `{characterizations}`; `drama_interaction` returns `{topology_turns, required_actors, pending_requests}`; and `drama_events` returns `{reviews, facts, block_new_reason}`. Appearance/eligibility and repetition tasks use the same persona client override and run concurrently with the other tasks. Repetition recognition is skipped until its metric window is ready. Characterization uses that same client only after casting, and is skipped when disabled or when no candidate matches the drawn actor, facet and counterpart. Each component has its own schema, preparation cache and up to two repairs. Recognition uses task-specific instructions, input fields and reachable schema definitions; the full facet catalog goes only to persona recognition. Within each request, committed prose occurs once and task windows reference turn IDs. Appearance/eligibility recognition receives the union of the recent metric window and the unprocessed appearance backlog. Repetition recognition receives only the recent metric window; characterization recognition receives that same recent window, offered candidates and the current direction/event context. Interaction receives its topology backlog plus the latest committed turn; events receives only turns after `WorldState.observed_through_turn_id`, explicitly listed in `event_turns`. Missing observation boundaries include the full backlog; a boundary outside the committed branch is rejected. Recognition receives committed foreground membership instead of offscreen action details. User-established scene and canon remain constraints; ordinary persona recognition omits the uncommitted player input. Event state retains directions, events and hooks, without protected-actor or payoff execution fields. Each component is semantically checked on a disposable preview with neutral placeholders for sibling tasks. Only the merged, fully validated result advances the real planner, narrows eligibility to final foreground, and performs the actual draw. Successful siblings remain reusable when another component fails; no component commits gameplay independently. Disabled drama invokes only background authorship. `WorldState` persistence remains v16.

Drama assesses only `persona_facets` per NPC, with committed-window turn references. Ordinary persona allocation retains its pressure and cooldown. Topology is identified as explicit per-turn structures, never a model repetition score: `independent_environment`, `dyadic`, `group`, `observer_comment`, actual participants, nonempty `initiators` drawn from those participants, and `matter`, a concrete interaction action from the committed turn. New schemas/output omit `quote`; earlier persisted `quote` values deserialize into `matter`. Solo structures contain one participant, dyads two and groups at least three. The prompt groups by concrete matters: shared presence and incidental comments do not merge local dyads into a group. A directed request may identify its recipient without inventing a reply; groups require shared participation in one matter. Distinct matters may share the same participant key; the scheduler deduplicates these relationships per turn. The prompt requires actual interactions; the wire no longer asks the model to generate roles/edges/stimulus to prove its own judgement. Every unprocessed committed turn is recognized, including empty turns; the last eight are retained.

Dyad and group structures also report a plausible range, `shortest` and `longest` (each `few_minutes`, `quarter_hour`, `half_hour`, `hour` or `hours`), and `duration_basis` (`stated` only for a length of the whole activity, else `common_sense`): how long such an interaction can plausibly last, not whether it should continue. Each turn also reports `scenes`: larger occasions such as breakfast, a nap or a queue, each with participants (the player included), the same range fields and `continues`, the index of the same occasion in the previous turn's scenes or null when it begins; the recognition input shows the previous turn's scenes as `previous_scenes`. One person belongs to at most one scene per turn. After refresh, `State::stamp` carries each dyad/group run's start (by category and participants) and each scene's start (by `continues`), using the end time of the turn before the first turn, with the first estimate; only a later `stated` range replaces it. Earlier snapshots' single `duration` bucket loads as a range from that bucket to itself (`until_condition` as a quarter hour to an hour). `pending_requests` lists NPC-to-NPC requests from the latest committed turn that were not answered in it.

The scheduler measures, for each structure in the latest committed turn, how many consecutive committed turns the same category and sorted participants have shared a structure. Topic and initiator changes do not reset the run; a missing intervening turn or regrouping does. Runs of two or more turns are considered, before persona draws and regardless of metric readiness, pressure or cooldown. Whether anyone actually leaves is decided by time, not turn count. Activity lengths are log-uniform over the recognized range (`intervention.activity_time`: minutes per span as the shortest and as the longest end), so nothing ends before its shortest plausible length and everything may after its longest. Each beat `self_leave` gives every NPC two verdicts. She may turn away from her dyads and groups if she can act, is unprotected, is not in a structure with the player that is still within its longest length, owes no answer to a pending request from a current partner, and passes a draw on the chance her most binding activity ends over the interval since the previous draw. She may walk away from her scene if, in addition, she passes a separate draw on her scene's own chance; someone in no scene may. For each considered key in sorted order, uniformly choose a participant who may turn away, excluding required and protected actors and any NPC sharing a latest-turn structure with the player; such NPCs may still be chosen as counterparts, so others can come to them but they never leave on their own initiative. Without such a participant the structure continues. Then equally draw omission or a new dyadic group; a rewire partner of someone who may not walk away from her scene is drawn from that scene. A target dyad with the selected actor as sole initiator cannot match a dyadic key that has itself lasted two turns; the same partner is legal when this changes initiation roles. Facet diversity, legal profiles and hard impact still apply; required counterparts are enforced. No legal pair, full direction capacity or no eligible event opening falls back to omission. Overlapping structures share an actor’s instruction, and reserved partners cannot subsequently be omitted.

`required_actors` reports concrete current player interactions and obligations; protected actors are completely exempt. Omission constrains only the Writer beat: no dialogue, action block or replacement silence description. Foreground, intentions, commitments and actual events remain intact. Omitted actors are excluded from new allocations, counterparts and designer proposals. Rewire directives state the old forbidden structure and target pair with explicit target initiators; proposals are not success evidence. Fresh topology directions suppress extra persona allocation, record normal allocation history, and preserve persona pressure/cooldown. Writer and Event Designer receive adjustments; debug state includes structure records, repeated keys, actor/action/partner decisions and skip/fallback reasons.

Each eligibility item reports `active_facets` with committed citations, including organically written facets. A currently active facet with `planner_interruptible=false` protects the whole actor from new facet assignment and counterpart draws. Effective protected directions also protect their actor even before realization. Protected actors are never replaced or approached by new directions. Opening proposals exclude protected actors, and Writer receives their protection contract. Protection does not prevent player choices or causal developments. The model still owns semantic recognition; local validation can check IDs and evidence turn boundaries, not their interpretation.

Directions form one list (`InterventionState.directions`); two-slot snapshots load their `main`/`parallel` into it. Each NPC belongs to at most one live direction, as a selection actor or a required counterpart. At most `intervention.max_direction_actors` NPCs hold directions; at capacity the ordinary draw is skipped. An NPC who may not turn away is excluded from casting (others may still approach her). One cast while her scene is too young to leave draws counterparts only from that scene; a drawn counterpart outside it, the player included, drops her selection, and kept selections carry `stays_in` (the scene), which the Writer receives on the beat she was drawn so she expresses the direction in place. When a direction is committed, everyone it occupies is first released from older directions, together with selections that required her as counterpart; directions left empty retire as `superseded`. Facts, events and requests are unaffected. Release happens at commit, so a failed opening consumes nothing.

## Realizations, actual events and setups

Each facet has explicit `profiles`: scale (`single_beat`, `multi_beat`), required/optional counterpart, participation/interaction relation, target (`scene_npc`, `scene_participant`, `player`, or `{specific: name}`), and weights. First choose a legal scale, then a legal relation profile, then an available counterpart; no pairing based on other selected facets. `scene_participant` includes approachable NPCs (able to act, or present in the final foreground though unable to act, such as asleep) and the current player in one counterpart pool, preserving the existing scale, relation and required/optional profile weights. General facets use this target; `maple_3` targets the player, while sister-specific facets, `shigure_3` and `azuki_5` retain their existing restrictions. Optional profiles can draw no counterpart. Named counterpart draws default to a 50% sister preference for 巧克力↔香草, 红豆↔椰子 and 枫↔桂 when the sister and other candidates are legal; all other named candidates equally share the remaining 50%. This applies to ordinary realization and topology rewire partner selection, preserves the optional no-counterpart probability, and leaves fixed/player-only targets unchanged. Both draws then multiply each busy NPC candidate's weight, per mille: an NPC present but unable to act gets `approach_floor_permille`; one in a latest-turn dyad or group (including one with the player) gets the chance her activity would have ended by now and, when approached from outside her scene, at most the chance her scene would have ended, at least the floor. Free NPCs, the player and the no-counterpart choice keep 1000. When no candidate is busy, weights and draw streams are unchanged. Without a legal sister, named candidates remain uniform; a sole legal candidate is always selected when a counterpart is drawn. Required offscreen counterparts remove the profile, never summon the actor. Facet `impact` is a hard editorial constraint: `single_or_multi_beat` allows both structures, `multi_beat_only` permits only multi-beat profiles. Configuration validation rejects incompatible profiles; sampling enforces the constraint as well. There are no branch/insert/interrupt/natural-transition modes or mode weights.

Characterization is an optional actor-local layer after the existing facet/profile/counterpart draw. `[drama_designer] characterizations_enabled` controls it, with `characterization_catalog_file` pointing to `prompts/drama-characterizations.json`; the default configuration enables52 source-reviewed candidates with explicit weight1. These weights are editable and are experimental defaults, not canon frequencies. The five candidates requiring unshipped sister facets remain research-only. Production facet descriptions incorporate14 generally applicable source-grounded research revisions; profile weights, impact and interruptibility stay unchanged. Narrow context-specific facet rewrites are not global replacements.

When enabled, only `drama_characterizations` receives candidate ID, actor, facet ID, fixed counterpart, meaning and prerequisite. After local casting, the committed-context candidate pool is narrowed to exact actor/facet/counterpart matches for newly allocated directions (including pending multi-beat openings). An empty pool adds no model call. Otherwise this check runs before creative design and Writer; applicability cannot change casting or counterpart selection. Existing directions are not reinterpreted. Assignment reuses the original draw seed, and independent preparation caching and bounded repair apply to the narrowed request. Candidates require positive weight and committed foreground membership for actor and NPC counterpart (the player is allowed); availability and protection are still enforced by the existing local draw. Newly arriving NPCs from the concurrent background task can receive ordinary facets, but gain candidate eligibility only at a subsequent committed boundary. The characterization task returns `{characterizations:[id,...]}` containing only applicable IDs; an empty list is valid and omitted candidates are inapplicable. The field is required when enabled; missing fields, duplicate or unknown IDs use the existing semantic-repair path. It judges applicability rather than preferred meaning: active invitations/teases need compatible material; response meanings need an established trigger. Uncommitted player input is not a trigger, including initialization. The characterization task receives only the recent metric window (default 8 turns) and compact `characterization_context` containing effective directions and active/waiting events. Characterization no longer requests full history. Old backlog is not evidence that an old trigger remains current; if prerequisites cannot be established from current context, omit the candidate. Repetition and appearance recognition run separately with their own windows. Other component payloads do not receive the candidate pool.

After ordinary or topology-rewire realization sampling, local code draws one positive-weight, applicable candidate matching actor/facet/counterpart exactly. No match means plain facet performance; it never redraws the facet or selects the partner automatically. Separate deterministic draw labels and exclusion of candidate configuration/pool from pre-existing sampling seeds preserve existing streams for otherwise identical assessments and state. Selection persists an optional `{id,characterization}`; old v16 selections without it remain readable. Writer/Event Designer receive only the chosen meaning, not prerequisites, reasons, weights, sources or archival variants. The counterpart remains free to respond without drawing a facet. Selection happens only on new allocation; no per-turn interpretation redraw or retrofit of old directions. Single-beat meanings retire next turn, including single-beat selections inside mixed directions; multi-beat meanings follow the existing direction lifecycle. Actual facts/commitments are unchanged by retirement. Sampling pools, applicable IDs and outcomes remain in diagnostic traces; no per-candidate rejection reasons are generated.


Ordinary persona casting includes every eligible, unprotected actor, including actors classified as `mostly_changing` and actors whose repetition metrics are not ready. Base turn/time pressure accumulates even without repetition; repetition still adds persona pressure. Actor weights retain the recent-casting discount `floor(1000 / (1 + recent_cast_count))`, multiplied by 2 for `mostly_repeating` actors and 1 otherwise. Facet exposure/miss weights and topology casting remain separate. Existing protection, cooldown, payoff priority, activity coupling and compatibility constraints still apply.

Single-beat emphasis expires before the next Planner request, even if unused; retirement does not falsely complete actual facts. Writer must close its action within that beat and avoid starting a new cross-beat matter from that facet. Multi-beat directions continue until a concrete resolution, interruption or the replacement of their members; mixed allocations retain multi-beat work without repeating old single-beat emphasis. These are executable lifetime and profile constraints; narrative compliance still depends on Writer and audits.

The initial catalog makes `shigure_4` multi-beat-only. Romantic closeness, accompaniment and Maple’s musical commitment facets are protected while active; food, comfort and play remain interruptible. These editorial defaults are visible and editable per facet in `prompts/drama-facets.json`; they are not model-generated quality ratings.

Event-level assignments remain pending until the designer supplies an eligible opening. The designer proposes five concise alternatives using the scene, compatible new details, selected profiles and eight recent actual events. Local sampling chooses uniformly; empty/invalid candidates preserve pressure and allocation history. Only the chosen opening reaches Writer. Proposals are not facts.

Production enables `[drama_designer.event_designer] opening_review_enabled`. After uniform selection of a legal new opening, `drama_opening_review` sends that single proposal and the same scene/history to the event-recognition assessment client (currently Sol). It checks causal continuity with established actions, not prose style or preferred plot. The review has its own prompt file and returns `{requires_revision, issues:[{actor,issue,required_change}]}`. A pass uses the original proposal. A substantive issue triggers one `drama_opening_revision` call to the independent event designer (currently Gemini), with a separate revision prompt; it returns exactly one opening, preserving actors and selection actors and passing the original eligibility checks. Diagnosis wording is not sent to Writer. Empty pools, setups and payoff proposals do not invoke this opening review.

This adds one assessment call per selected new opening and a designer call only when revision is required. It does not add a second semantic review after revision; normal Writer audits still apply. Generation, diagnosis and revision have independent preparation caches keyed by their inputs/prompts/models; retry after Writer failure reuses them. Review/protocol failures, invalid revisions or timeouts fail the tentative turn without committing or consuming the allocation; no alternate candidate is drawn as a fallback. Each call uses the configured event-designer timeout and the existing bounded protocol-repair allowance. Both new model stages are persisted for diagnosis and usage accounting. Disabling `opening_review_enabled` restores direct delivery of the selected proposal to Writer.

Planner feedback is incremental. Direction reviews still report each effective direction’s status, but `evidence=[]` preserves its established evidence; new unique actor/facet items are appended and explicit realization reversal is rejected. Eligibility retains per-NPC availability, exclusions and active facets, but drops the redundant participation explanation. Background visible changes still require their perception basis.

`facts.events` creates new actual events once. `facts.event_updates` contains existing IDs plus current status/unresolved/player dependency and only newly added changes/citations. Stable actors, provenance, cause and matter come from storage. Unchanged events/hooks are omitted; omission never closes them. Hook reviews append unique new citations, preserve prior establishment, and still require newly committed evidence to mark recovery. Unknown IDs, duplicate IDs, closed-item rewrites and invalid citations fail atomically.

`CreativeState.events` records actual committed activities and events, including spontaneous Writer activities. Status is `active`, `paused`, `waiting`, `completed` or `interrupted`. `unresolved` contains concrete unanswered requests, explicitly stated intentions or commitments; “still playing” is not a pending task. Active and paused activities may have no outstanding request. Waiting still requires both a concrete unresolved item and an actual player dependency. Pause/resume/close updates require committed evidence; archived completed/interrupted events cannot reopen. Paused events remain in recognition context and do not trigger closed-event hook generation. There is no automatic expiry or guaranteed resumption.

A `paused` direction review ends its creative emphasis with a `paused` exit, retaining its source event and requests. The same event can later resume from committed actions while its former direction stays archived; no facet redraw, old opening or new event is required. Active direction reviews require a related active/waiting event, paused reviews require a related paused event and no live related events, and waiting reviews require a waiting event with a player dependency.

Writer receives active/waiting events in `actual_events` and suspended activities in `paused_events`. Consumed openings and duplicate `established_interaction` progress are omitted from Writer direction briefs. Writer receives live directions per actor as `directions_by_actor` (`new` marks this beat's) and newly replaced members in `replaced_actors`, without any requirement to explain where they went or when they return. A topology omission/rewire involving an old, unprotected direction suspends its emphasis for this beat via `suspended_directions`, while retaining event facts; it does not claim the activity has already paused before Writer acts. New directions and protected directions retain their requirements. Actual pause is recognized from submitted actions, not absence of dialogue. Neither paused events nor suspended emphasis require a spoken promise to return. Previously stated intentions remain valid without being restated every turn.

This is an additive v16 schema change: previous status spellings and stored fields still decode, so no database migration or historical narrative rewrite is performed. Existing generic unresolved labels are not reinterpreted by string matching; subsequent recognition reconciles them against submitted facts under the concrete-request rule.

Each actual event closure attempts setup generation once, batching closures. Up to five candidates per closure; empty is allowed. A selected new detail is `proposed` until final text establishes it; existing details need committed-turn evidence. Hooks retain future direction, earliest time and required/invalidating conditions; future direction is not a promised outcome. Conditions are advisory and may be empty, not an exhaustive checklist. Planner judges continued viability from committed prose and may invalidate a hook when its premise naturally ends, is superseded, or its original opportunity has passed, citing the relevant turns and explaining the change. Temporary unavailability, silence, elapsed turns, offscreen presence, or direction replacement alone do not invalidate a hook; pending commitments remain grounded in actual prose. Ready hooks take priority over fresh facet allocation, oldest readiness first, at most one per turn. Explicit refusal blocks recovery. Event Designer proposes payoff openings, Writer unfolds them, and only new committed evidence marks recovery. No automatic expiry.

Writer defaults to Antigravity `gemini-4-argon-low` with low effort; Event Designer independently retains `gemini-3.8-flash-low` with low effort; Interaction recognition defaults to Codex app-server `gpt-6.1-sol` with medium effort (`NEKOS_PLANNER_*`). Persona and event recognition independently default to Codex app-server `gpt-6.1-sol` with medium effort (`NEKOS_DRAMA_ASSESSMENT_*`, CLI `--drama-assessment-*`); `with_drama_assessment` overrides these two components for library callers. Their repairs, prepared-cache identity and stage metadata use the selected assessment client. Persona alone can override that client with `NEKOS_PERSONA_BACKEND`, `NEKOS_PERSONA_MODEL`, optional `NEKOS_PERSONA_REASONING_EFFORT` (medium by default) and `NEKOS_PERSONA_THINKING_ENABLED` (CLI `--persona-*`, library `with_persona`). Without the override, persona retains the assessment client. The local production configuration selects Claude Code `claude-opus-5-5` medium for persona; event recognition retains Sol. Persona repairs, cache identity, lifecycle and stage metadata follow its override. Background authorship independently defaults to Codex app-server `gpt-6.1-sol` with medium effort (`NEKOS_BACKGROUND_PLANNER_BACKEND`, `NEKOS_BACKGROUND_PLANNER_MODEL`, `NEKOS_BACKGROUND_PLANNER_REASONING_EFFORT` and optional `NEKOS_BACKGROUND_PLANNER_THINKING_ENABLED`). CLI equivalents use `--background-planner-*`. Both lanes remain parallel; repairs, prepared-cache identity and stage metadata use each lane's own client. Library callers using only `with_planner` retain a shared client; `with_background_planner` overrides background calls. Corrector defaults to Codex app-server `gpt-6.1-sol` with medium effort, while Antigravity remains selectable. The default process backends use local login identities, not API keys. `NEKOS_EVENT_DESIGNER_BACKEND` independently selects `antigravity` or `gemini`; model/effort use `NEKOS_EVENT_DESIGNER_MODEL` and `NEKOS_EVENT_DESIGNER_REASONING_EFFORT`. Direct Gemini requires `GEMINI_API_KEY` and an API model name such as `gemini-3.8-flash`. Event Designer never reuses Writer history or audit lanes. `[drama_designer.event_designer]` defaults to five candidates, eight recent events and a 180-second total creative deadline. With the activity gate disabled, ordinary turns without creative demand add no Event Designer call; with it enabled, the short classification call runs even when no creative opening is needed. `:debug drama` shows a Chinese summary of current directions, open actual events, hook status counts and the latest committed draw. Use `:debug drama draw` for the saved draw trace (including skipped draws and its recorded turn), `:debug drama history` for retired directions in reverse exit order, and `:debug drama <id>` for full direction/event/hook details. `:debug drama json` retains the full JSON state and `direction_debug` structure. Uncommitted or failed attempts remain available through `:debug attempt`.

Writer has a specialized interface because it preserves provider-native history and same-attempt reasoning signatures. Explicit cache creation, renewal and counting are an optional `ExplicitCache` capability. Inline backends do not implement unsupported cache operations. Corrector always receives a scoped call; HTTP backends use the context directly, and persistent process backends manage their conversations. Session lifecycle and policy live in `inference.rs`, lock/formula helpers in `conversation.rs`, and native protocols in backend modules. Usage aggregation lives in `Usage`.

Background assessment receives only facet IDs, characters, descriptions, boundaries, impact and interruptibility, selected direction specifications/progress, and actual events/hooks. It does not receive sampling configuration, profile pools, allocation/appearance histories, missed bonuses, pressure or random draw traces. Full committed history, metric windows and unprocessed appearance evidence remain available; the shared persona guide is unchanged. Preparation-cache fingerprints still include the complete drama configuration even though it is not sent to the model. Antigravity logs per-step token usage and elapsed completion time plus the measured-step count at the structured result, separating internal CLI generation steps from NEKOS request retries; these counters are diagnostic, not additional model calls.

## Adding another LLM call

Define its input and output types in the owning business module. Generate its schema there, create a `StructuredRequest`, call a configured `StructuredClient`, and decode the result. Apply domain validation to tentative state before committing. Add a mock-provider contract test and a state-boundary regression when applicable.

A new call does not need another method on every provider, another optional field on `BackgroundOutput`, or another version branch in the planner. If it needs history or session reuse, construct a scoped `LogicalContext` and use inference execution; component code selects authority and history, while the backend/session manager selects persistence and caching. Retry/replay and stage logging belong to the workflow using the call. Extract a common workflow helper when multiple real calls share those rules. The current implementation does not introduce a speculative workflow graph or plugin registry.

## Compatibility boundaries

Configuration declares each audit's required `task` (`general`, `continuity`, or
`character`) separately from its diagnostic `name`. Names are unique labels;
renaming one does not select a schema or change domain authority. Validation requires
one continuity task and, when the voice monitor is enabled, one character task.
There is no implicit task inference or fallback to legacy names. Existing local
configuration files must add explicit tasks as shown in `prompts.toml`.

Current execution APIs have one representation each. Old Corrector-thread operations,
Writer-cache operations and their exported legacy record types are removed. The CLI
alone retains a small decoder for historical cache stage logs. Migration tests seed
old SQL rows directly. Balance retains relation recognition and category suppression;
absence-based relation draws, gate/sign helpers and their configuration fields are
removed, including from the production catalog. Historical probe reports describe
past experiments rather than supported execution paths.

Historical data compatibility belongs at explicit boundaries. `WorldState::decode`
accepts historical v16 shapes via `world/migrate.rs`: two-slot directions, old duration
buckets, renamed topology matter, earlier evidence text and added-field defaults.
The converter targets known stored fields and leaves diagnostic payloads intact.
Domain types contain only current fields; model output validation never uses the
converter. Unsupported world versions are still rejected without rewriting history.
Database migrations remain one-time startup work, with preserved historical data;
normal reads/writes must not inspect old layouts or mirror writes into old tables.
The `canonical-scene-layout-v1` migration backs up old scene rows, rebuilds the current
scene layout, verifies foreign keys and records its marker atomically. Failure rolls
back the layout and backup, and restores FK enforcement. Daily imports use one INSERT
shape for both migrated and fresh databases.

## Storage and configuration migration

v16 snapshots require per-actor persona metrics, committed topology records and per-beat adjustments. v15 and earlier snapshots are rejected without rewriting them. Active business payloads live in `initial_documents` and `commit_documents`, keyed by kind and explicit schema version. The one-time `component-documents-v1` migration imports existing v16 worlds, narratives, native Writer responses and Balance labels without rewriting the original tables. Older world versions retain their version and are still rejected by the business decoder. The old business tables remain historical data; new commits do not mirror writes into them. Preparations retain the existing `activity_planner_steps` table, and recomputable labels now use `derived_documents`. The preparation store also caches creative requests with schema, instructions, configuration, model, branch state and input fingerprints. Gameplay and creative lifecycle are committed atomically with final text; failures preserve prepared results but do not consume draws. Forks inherit their actual boundary, not later events or hooks.

Business reads and writes are exposed by `repository::Repository`, constructed from a borrowed neutral `Storage`. No business methods are attached to `Storage`. Workflows use the repository for world, narrative and label codecs, and the neutral store for commit metadata, inference records and preparations. Obsolete planner-step and canonical-marker convenience entry points have been removed; pinned commit history is available through `Storage::history_from_head`.

Rename `NEKOS_ACTIVITY_PLANNER_*` to `NEKOS_PLANNER_*` and CLI `--activity-planner-*` to `--planner-*`. Removed `NEKOS_DIRECTOR_*` and `--director-*` settings are no longer used. Debug the committed state with `:debug world` or `:debug drama`. Old version configuration and the ineffective `max_probability` setting are rejected.

## Reproducible model experiments

One-off probes depending on random temporary directories or a personal gameplay database have been removed from the default Cargo targets. Their historical source remains in Git. Use `tools/src/bin/structured_probe.rs` with explicit instruction, input and schema files and an explicit output path. It uses storage-free transports, never commits gameplay, and executes a model call only when invoked:

```sh
cargo run -p nekos-tools --bin structured_probe -- \
  --backend codex --model YOUR_MODEL \
  --instructions instructions.txt --input input.json \
  --schema schema.json --output result.json
```

Other supported backends are `antigravity`, `gemini`, `openai` and `openrouter`. HTTP backends read their API keys from environment variables. Store reproducible input artifacts alongside experiment results; do not depend on a random `/tmp` path.

For the new business schemas use `tools/src/bin/drama_probe.rs` with `--phase opening|setups|payoff --input input.json --output request.json`. By default this exports instructions/input/schema without networking. Add `--call` only to explicitly run an isolated model probe using account/API quota; default backend is `antigravity`, or select `--backend gemini --model gemini-3.8-flash`. Input supplies scene, foreground, player boundary, committed turns and phase-specific task (selected direction, closed events or established hook). The probe never opens a gameplay database. Mock tests validate wiring, not narrative quality; live Writer/Corrector acceptance remains unrun.

Evidence references contain only committed turn numbers, checked against the branch (or the configured metric window). Appearance records contain actor/facet IDs and their enclosing turn. Model-facing schemas omit quote text, direction evidence observations, and review reason/established_interaction. The event ledger supplies direction progress from its matter and unresolved actions. Historical v16 text fields are removed at the stored-world decode boundary; they are absent from current domain types. Topology keeps its concrete matter to prevent accidental merging of unrelated interactions.

Background and recognition receive recent committed context plus explicit unprocessed recognition batches and existing state. Recognition no longer receives historical topology records, since repetition is computed locally. Required-actor and exclusion reasons remain operational constraints, not a chain-of-thought report.

Setup generation for newly closed events runs concurrently with opening/payoff generation. Both use the same pre-design state and have independent cache/repair/timeout handling; new hooks can only become proposed or established, so they cannot be chosen for payoff in this batch. Results and usage are recorded before failures propagate, and world effects remain atomic. Writer still waits for merged planning and creative decisions. Parallel requests reduce the serial critical path but do not guarantee a particular provider latency or reduce total request count.

Planner inputs include only active/waiting events and proposed/established/ready hooks. Completed/interrupted events and recovered/invalidated hooks remain in persistent state for ID validation and debug inspection, but no archive ID/summary is sent for recognition. Event Designer retains its independent recent-event summaries. This input filtering leaves v16 persistence and session compatibility unchanged.

Initiation uses a counterfactual test preserving environmental stimuli: removing others’ speech/actions leaves independent initiation meaningful but removes a response’s actual trigger or reference. Speech order, assertiveness and hypothetical personality tendencies are not role evidence. Independent environmental reactions remain solo records. Proposal constraints do not prove a role change succeeded; only later committed recognition does.

## Reliability migration and preparation identity

Opening an older database applies the named `narrative-newlines-and-history-v1` migration once. Fresh databases record it without converting data. The migration converts literal `\r\n` / `\n` in committed narrative text to line breaks, backs up affected text in `narrative_migration_backups`, and backs up all original Writer responses in `writer_response_migration_backups`. Legitimate literal backslash text in an older database is also converted; the backups retain its original value. Earlier startup conversions cannot be recovered retroactively.

The migration deletes `writer_responses`, `writer_caches` and `activity_planner_steps`, and deactivates Corrector threads. Writer history then falls back to committed narrative text; Corrector conversations are rebuilt from canonical context. Provider-side cache objects and conversations are not deleted remotely. World snapshots and generation diagnostics remain unchanged. Backup writes, text conversion, local invalidation and the `schema_migrations` marker are committed in one transaction; failure rolls them all back. Reopening does not repeat conversion or discard newly established caches. The next generation may pay the cost of rebuilding context.

To recover a literal backslash passage, stop all runtime processes, copy the database with SQLite's backup mechanism, and inspect the matching backup row. Restore the selected turn's `original_text` into its `nekos.narrative` document inside a transaction, delete its `nekos.response.writer` document, clear derived labels, `writer_caches` and `activity_planner_steps`, and deactivate Corrector threads before committing. Keep the migration marker so the restored passage is not converted again. For example, after replacing `TURN_ID` with the intended turn:

```sql
BEGIN IMMEDIATE;
UPDATE commit_documents
SET payload_json = json_set(payload_json, '$.narrative', (
    SELECT original_text FROM narrative_migration_backups b
    WHERE b.turn_id = commit_documents.turn_id
      AND b.migration_name = 'narrative-newlines-and-history-v1'
))
WHERE turn_id = 'TURN_ID' AND kind = 'nekos.narrative' AND EXISTS (
    SELECT 1 FROM narrative_migration_backups b
    WHERE b.turn_id = commit_documents.turn_id
      AND b.migration_name = 'narrative-newlines-and-history-v1'
);
DELETE FROM commit_documents WHERE turn_id = 'TURN_ID' AND kind = 'nekos.response.writer';
DELETE FROM derived_documents;
DELETE FROM writer_caches;
DELETE FROM activity_planner_steps;
UPDATE corrector_threads SET active = 0, updated_at = unixepoch() WHERE active = 1;
UPDATE backend_conversations SET state = 'stale', record_json = json_set(record_json, '$.state', 'stale');
DELETE FROM backend_prefix_caches;
COMMIT;
```

The original native responses remain available for inspection, but should not be restored into active Writer history after narrative repair, since they can disagree with the committed text. This recovery changes textual representation only, not world snapshots or event evidence.

`StructuredClient::cache_identity()` is optional. Its default `None` disables persistent preparation caching for custom clients. Built-in transports return a non-secret fingerprint of the model, endpoint/provider and inference defaults; process identities also include their binary and working-directory root. Codex's temporary PID suffix and Antigravity's per-instance UUID are excluded so identical configurations can replay after restart. `StructuredRequest::preparation_key` combines this identity with the request name, system/developer instructions, schema, ordered input/cache boundaries and call options under `nekos-preparation-v2`. Older preparation keys are not reused. `ConfiguredClient` applies default call options while preserving explicit request overrides, and includes its defaults in the identity. Credentials are excluded from the fingerprint.

Planner, Background Planner and Drama Assessment thinking switches now distinguish omission from explicit `true`/`false`. Omission retains existing defaults: Gemini uses its disabled/minimum-thinking setting; other backends retain their configured reasoning effort. HTTP backends apply explicit switches. Codex and Antigravity reject explicit `false` before opening the database. Remove old `NEKOS_*_THINKING_ENABLED=false` environment entries for those process backends; leaving a variable empty is not equivalent to omitting it. Explicit per-call options override CLI defaults. All enabled component models, API keys and OpenRouter provider settings, including the independent Assessment client, are checked before opening storage.

## Session export

In the REPL, `:export <path>` saves the current session as UTF-8 Markdown:

```text
:load
:load <session-id>
:export session.md
```

The export includes each committed turn's sequence number, in-world end time,
player input and final narrative, in chronological order. Empty player input is
shown as `(continue)`. It follows the same parent-turn chain as `:debug history`,
including inherited history before a fork and excluding other branches. Drafts,
audits, suggested options and model logs are omitted. An empty session exports a
header with zero turns.

Paths are relative to the working directory unless absolute. Spaces in paths are
accepted without surrounding quotes. The parent directory must already exist;
existing files are never overwritten. Successful export prints the turn count
and destination. Export reads stored history without making model calls.

### Corrector proposal rejection feedback

Writer audits and final verification can return `proposal_rejections` (default `[]` when reading older payloads). Each rejection identifies a turn-scoped `proposal_catalog` reference for an opening direction, proposed setup hook or selected payoff, and records `scope`, `faulty_premise`, `basis` and nullable `future_impact`. The scope is `current_proposal` or `future_plan`; only the latter requires a nonempty explanation of continuing impact. A rejection requires a revision verdict. Invalid references, missing grounds and contradictory verdicts use up to two protocol-correction calls, matching the planner's bounded allowance; normal successful audits add no calls. These fields and validation are independent of the reviewer model. Review remains within the existing specialist or final-verification scope, rather than judging entertainment value.

The review pipeline merges matching proposal/premise/scope reports, removes rejected creative instructions from the effective revision inputs, and adds the rejected premises to hard repair/verification requirements. It never redraws or invokes Designer during revision. New rejections found during final verification or revised continuity auditing participate in the same repair loop. A current opening rejection clears its opening; a future-plan rejection removes its live creative direction. A current payoff rejection clears only the selected performance and keeps a valid hook eligible for a freshly generated payoff. A future hook-plan rejection disables future execution without changing the hook's established detail, evidence or narrative status. A rejected, still-unestablished setup is excluded from effective setup instructions; later independent establishment can preserve its valid details. Parent actual events are not deleted by rejecting a setup or creative direction.

`creative.proposal_rejections` archives the original selected proposal, reviewer source, turn and grounds separately from narrative `Invalidated` hook status. Archived rejected creative text is omitted from model projections; feedback and disabled-plan flags are provided instead. Planning and preparation-cache inputs include this feedback, and turn-scoped references prevent an old performance rejection from rejecting a later performance of the same hook. Actual events continue to be recognized from committed final narratives; review feedback is never evidence that an event occurred or a hook was recovered. Current state has no inferred cross-hook dependency graph: only the directly referenced direction/hook and its pending creative execution are stopped.

Rejection records and plan changes are applied to the tentative world snapshot and saved atomically with an accepted final narrative through the existing gameplay commit. Failed generation, failed verification, failed protocol correction and commit conflicts do not save gameplay changes. Forks inherit feedback at their normal committed boundary. Existing v16 snapshots remain readable and no historic session is rewritten.
