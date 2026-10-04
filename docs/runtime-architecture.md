# v11 runtime and LLM call boundaries

NEKOS supports configuration version 11 only. Create a new session with `:new`; older sessions are preserved, not inferred or migrated. `[planner]` retains sparse background endpoint authorship. Drama now separates realization profiles, actual events and optional setups/payoffs; there is no sequence outline or per-beat script.

The runtime has three stages:

1. `plan_world`: obtain one background endpoint and drama assessment, validate locally and save accepted preparation for replay. Then make independent creative calls only when needed: batched setups for newly closed actual events; an event opening for an event-level allocation; or a priority payoff. Each call has a deadline and at most two protocol repairs. State remains tentative.
2. `generate_reviewed`: choose Writer cache/history, generate a draft, run specialist audits, revise and verify. The continuity audit supplies elapsed time from the settled endpoint.
3. `run_attempt` commits the final narrative, world snapshot, usage and request identity together. Writer or audit failure cannot advance world state. Forks inherit the committed boundary.

## Business contract versus transport

`src/llm.rs` defines the provider-independent contract. `StructuredRequest` carries a call name, system and developer instructions, text or ordered text parts, an explicit JSON Schema, and `CallOptions`. Its name labels the output contract; it is not a cache identity or a business-role selector. Ordered parts can hint at cache boundaries; backends without those wire features concatenate the text in order.

`StructuredClient` is implemented directly by `GeminiClient`, `OpenAiClient`, `OpenRouterClient`, `CodexTransport` and `AntigravityTransport`. Stateless transports do not require gameplay storage. OpenRouter shares the OpenAI-compatible HTTP request and response implementation; history calls select strict schema output while portable stateless calls retain JSON mode plus local validation. Provider normalization works on a schema copy. `StructuredRequest::decode` checks the original business schema before deserializing.

The default `ModelOutput<T>` contains value, usage, metrics and unit context. Its typed context parameter carries extra metadata only when an interface needs it: `NativeOutput<T>` / `WriterOutput<T>` carry opaque `ModelContent`, and `CorrectorOutput<T>` carries a provider conversation continuation. An ordinary structured call cannot expose Writer history or Corrector continuation fields. Native message JSON retains the same `role` and `parts` representation in storage.

`src/role_client.rs` owns the HTTP Writer and Corrector adapters, their output schemas and audit conversions. Role adapters call transports; transports do not call role adapters. Process-backed scoped adapters own gameplay storage, canonical context, attempt reconciliation and rotation, and delegate inference to their storage-free transports. Antigravity reports initialization before sending user input through `ConversationHooks`, allowing the scoped adapter to persist in-flight state before inference; failures invalidate that state through the same hook. The transport has no access to `CorrectorScope` or storage. Native session mechanisms are crate-local APIs: Codex exposes start, resume, archive, injection and turn execution; Antigravity accepts an optional native conversation id and optional lifecycle hooks. A new business adapter can use these mechanisms without adopting gameplay audit state.

Call options override client defaults for one invocation; they never mutate the client. Output token limits must be positive, and explicit disabled thinking cannot accompany a non-`none` reasoning effort. Unsupported explicit options fail before network or process I/O:

| Transport | Thinking toggle | Reasoning effort | Output token limit | Explicit cache key |
| --- | --- | --- | --- | --- |
| Gemini | supported | unsupported | supported | unsupported |
| OpenAI | supported | supported | supported | supported |
| OpenRouter | supported | supported | supported | unsupported |
| Codex / Antigravity | disabling unsupported | supported | unsupported | unsupported |

Gemini's explicit cache objects remain a separate `ExplicitCache` capability. A cache key, cache-boundary hints and a provider-managed cache object are different mechanisms. Provider effort strings retain their backend meaning; there is no claim of equal reasoning budgets across models. HTTP deadlines, transport retries and credentials remain client configuration.

`BackgroundPlanner` owns the concrete `BackgroundOutput` schema and all endpoint and evidence checks. Its output is directly `{background, drama, appearances}`. It no longer uses an optional-field envelope shared with incompatible protocols. `WorldState` contains background, independent drama and observation/time boundaries. Intervention and diversity configuration are concrete required types; neither selects the runtime protocol.

Drama retains eligibility validation, three binary metrics (expression, persona_facets, interaction_topology), direction reviews and independent actor/facet sampling. `scene_focus` and its pressure/weight effects are removed; expression is recorded only. Actual appearances and missed allocations remain separate from assignment history.

## Realizations, actual events and setups

Each facet has explicit `profiles`: scale (`moment`, `interaction`, `event_opening`), required/optional counterpart, participation/interaction relation, target (`scene_npc`, `player`, or `{specific: name}`), and weights. First choose a legal scale, then a legal relation profile, then an available counterpart; no pairing based on other selected facets. Optional profiles can draw no counterpart. Required offscreen counterparts remove the profile, never summon the actor. Scale is not emotional intensity.

Event-level assignments remain pending until the designer supplies an eligible opening. The designer proposes five concise alternatives using the scene, compatible new details, selected profiles and eight recent actual events. Local sampling chooses uniformly; empty/invalid candidates preserve pressure and allocation history. Only the chosen opening reaches Writer. Proposals are not facts.

`CreativeState.events` records only actual committed events with exact text citations: cause, matter, changes, unresolved actions, player dependency and status. It also accepts spontaneous Writer events. Direction-slot replacement does not end them. No automatic expiry or whole-scene completion requirement.

Each actual event closure attempts setup generation once, batching closures. Up to five candidates per closure; empty is allowed. A selected new detail is `proposed` until final text establishes it; existing details need exact citations. Hooks retain future direction, earliest time and required/invalidating conditions; future direction is not a promised outcome. Planner reviews evidence/conditions in the normal update. Ready hooks take priority over fresh facet allocation, oldest readiness first, at most one per turn. Explicit refusal blocks recovery. Event Designer proposes payoff openings, Writer unfolds them, and only new committed evidence marks recovery. No automatic expiry.

Writer/Event Designer default to Antigravity `gemini-3.8-flash-low` with low effort; Planner defaults to Antigravity `gemini-3.8-flash-medium` with medium effort. Corrector defaults to Codex app-server `gpt-6.1-sol` with medium effort, while Antigravity remains selectable. The default process backends use local login identities, not API keys. `NEKOS_EVENT_DESIGNER_BACKEND` independently selects `antigravity` or `gemini`; model/effort use `NEKOS_EVENT_DESIGNER_MODEL` and `NEKOS_EVENT_DESIGNER_REASONING_EFFORT`. Direct Gemini requires `GEMINI_API_KEY` and an API model name such as `gemini-3.8-flash`. Event Designer never reuses Writer history or audit lanes. `[drama_designer.event_designer]` defaults to five candidates, eight recent events and a 180-second total creative deadline. Ordinary turns without creative demand add no call. `:debug drama` includes profiles, counterparts, draw traces, event evidence and hook status/reasons.

Writer has a specialized interface because it preserves provider-native history and same-attempt reasoning signatures. Explicit cache creation, renewal and counting are an optional `ExplicitCache` capability. Inline backends do not implement unsupported cache operations. Corrector always receives a scoped call; HTTP backends use the context directly, and persistent process backends manage their conversations. Rotation policy and lane locks live in `conversation.rs`; process protocols and recovery remain in their own backend modules. Usage aggregation lives in `Usage`.

Background assessment receives only facet IDs, characters, descriptions and boundaries, selected direction specifications/progress, and actual events/hooks. It does not receive sampling configuration, profile pools, allocation/appearance histories, missed bonuses, pressure or random draw traces. Full committed history, metric windows and unprocessed appearance evidence remain available; the shared persona guide is unchanged. Preparation-cache fingerprints still include the complete drama configuration even though it is not sent to the model. Antigravity logs per-step token usage and elapsed completion time plus the measured-step count at the structured result, separating internal CLI generation steps from NEKOS request retries; these counters are diagnostic, not additional model calls.

## Adding another LLM call

Define its input and output types in the owning business module. Generate its schema there, create a `StructuredRequest`, call a configured `StructuredClient`, and decode the result. Apply domain validation to tentative state before committing. Add a mock-provider contract test and a state-boundary regression when applicable.

A new call does not need another method on every provider, another optional field on `BackgroundOutput`, or another version branch in the planner. If it needs persistent conversations or native Writer history, use the native history or conversation mechanism with a business adapter that owns its context and persistence policy; do not silently reuse an audit lane. Retry/replay and stage logging belong to the workflow using the call. Extract a common workflow helper when multiple real calls share those rules. The current implementation does not introduce a speculative workflow graph or plugin registry.

## Storage and configuration migration

v11 snapshots require the new event/setup state. v10 and earlier snapshots are rejected without rewriting them. Existing SQLite `activity_initial_states`, `activity_snapshots` and `activity_planner_steps` names remain physical storage identifiers. The preparation store also caches creative requests with schema, instructions, configuration, model, branch state and input fingerprints. Gameplay and creative lifecycle are committed atomically with final text; failures preserve prepared results but do not consume draws. Forks inherit their actual boundary, not later events or hooks.

`canonical_markers_after` uses one recursive SQL query to read only the current branch suffix, stopping at the supplied committed boundary and formatting markers in a batch. It does not load the entire transcript and issue another query per marker.

Rename `NEKOS_ACTIVITY_PLANNER_*` to `NEKOS_PLANNER_*` and CLI `--activity-planner-*` to `--planner-*`. Removed `NEKOS_DIRECTOR_*` and `--director-*` settings are no longer used. Debug the committed state with `:debug world` or `:debug drama`. Old version configuration and the ineffective `max_probability` setting are rejected.

## Reproducible model experiments

One-off probes depending on random temporary directories or a personal gameplay database have been removed from the default Cargo targets. Their historical source remains in Git. Use `examples/structured_probe.rs` with explicit instruction, input and schema files and an explicit output path. It uses storage-free transports, never commits gameplay, and executes a model call only when invoked:

```sh
cargo run --example structured_probe -- \
  --backend codex --model YOUR_MODEL \
  --instructions instructions.txt --input input.json \
  --schema schema.json --output result.json
```

Other supported backends are `antigravity`, `gemini`, `openai` and `openrouter`. HTTP backends read their API keys from environment variables. Store reproducible input artifacts alongside experiment results; do not depend on a random `/tmp` path.

For the new business schemas use `examples/drama_probe.rs` with `--phase opening|setups|payoff --input input.json --output request.json`. By default this exports instructions/input/schema without networking. Add `--call` only to explicitly run an isolated model probe using account/API quota; default backend is `antigravity`, or select `--backend gemini --model gemini-3.8-flash`. Input supplies scene, foreground, player boundary, committed turns and phase-specific task (selected direction, closed events or established hook). The probe never opens a gameplay database. Mock tests validate wiring, not narrative quality; live Writer/Corrector acceptance remains unrun.
