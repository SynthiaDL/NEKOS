# Repository instructions

## Documentation and worklog

- `docs/` contains maintained design, operational contracts and adopted evidence. Start at [docs/README.md](docs/README.md).
- `worklog/` is local and ignored by Git. Put session notes, experiment inputs/outputs, raw model responses, measurements, temporary conclusions and unadopted proposals there, for example `worklog/2026-10-20-topic/`.
- Worklog may span sessions and may become stale. It has no maintenance or cleanup requirement. Do not force-add it, create tracked session logs, or treat its contents as current requirements.
- When an experiment changes the design, distill the adopted decision, its rationale and limits into the relevant maintained document. A tracked document must stand on its own without local worklog files or `/tmp` artifacts.
- Update affected documentation in the same change as code, configuration or contract changes. Keep one authoritative description; reference prompt/configuration files rather than copying them into documentation.
- Unimplemented ideas belong in worklog until adopted as an explicit design proposal. Clearly distinguish proposed behavior from implemented behavior in any adopted proposal.
- Keep reusable fixtures in their existing test/tool locations and stable source evidence in `docs/reference/` (inspect and maintain `docs/reference/characterization-evidence.json` via `cargo run -p nekos-tools --bin evidence`); these are not disposable worklog. Strip temporary experiment batch prefixes and ad-hoc sample files before promoting catalogs or scenes into tracked directories.

## Development and design changes

Read [development rules](docs/development.md) before changing code. Use them to place changes, evolve contracts, migrate callers and select meaningful validation. Current architecture documents describe the implementation; file layout, stage counts and model assignments are not permanent constraints.

Finish contract, helper or naming changes across the whole workspace (`src/`, `tools/`, `tests/`, `prompts/`, `scenes/`, `docs/`) in the same change: check owner helpers before open-coding conversions or slices, remove dead callers/wrappers, and verify paired write/read or cache paths share one construction function.

For a change to an architectural rule or a temporary exception, document the concrete need, rejected alternatives, affected scope/invariants and validation in the relevant maintained document before implementation. Temporary exceptions also need an observable exit condition and migration path. Keep adopted rules and implementation consistent in the same change. Before implementing a rule change or temporary exception, notify the user, link the concrete proposed design change, summarize it, and explicitly ask the user to read and approve it. Wait for explicit approval of that specific change before implementing code or configuration that breaks the rules. General task authorization, silence or elapsed time is not approval. Do not implement first or rewrite the rules to bypass approval. Investigation and proposal preparation may continue while waiting. Do not ask again when the user has already read and explicitly approved the same concrete change. Routine changes that follow existing rules may proceed autonomously within the authorized scope.

## Design boundaries

Follow [runtime architecture](docs/runtime-architecture.md): workflow owns scheduling and commit policy, components own business contracts, inference and storage remain business-neutral. Represent behavior-affecting semantics explicitly; do not recover them by scanning prompts or diagnostic labels.

## Explicit configuration

All configuration choices must be written explicitly. Keep business model settings, prompts and policy parameters independent per function, even when their current values match. Do not inherit another function's settings, silently supply defaults, split a combined prompt by heading, or append global shared instructions implicitly. Put recommended values in the complete tracked configuration/examples. Disabled, unlimited and automatic modes must use explicit variants or literals rather than `""`/`0` sentinels, and deserialization structs must match each function's real fields without dead placeholder keys, `Default`/`#[serde(default)]`, or embedded prompts in production config types. Only genuinely common infrastructure settings may be shared within their declared provider/backend scope; infrastructure values must also be explicit. Reusing code must not couple configurations. See [configuration design and migration](docs/configuration.md) for the implemented configuration contract and extension rules. Any exception requires the user's prior review and explicit approval.
