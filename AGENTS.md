# Repository instructions

## Documentation and worklog

- `docs/` contains maintained design, operational contracts and adopted evidence. Start at [docs/README.md](docs/README.md).
- `worklog/` is local and ignored by Git. Put session notes, experiment inputs/outputs, raw model responses, measurements, temporary conclusions and unadopted proposals there, for example `worklog/2026-10-20-topic/`.
- Worklog may span sessions and may become stale. It has no maintenance or cleanup requirement. Do not force-add it, create tracked session logs, or treat its contents as current requirements.
- When an experiment changes the design, distill the adopted decision, its rationale and limits into the relevant maintained document. A tracked document must stand on its own without local worklog files or `/tmp` artifacts.
- Update affected documentation in the same change as code, configuration or contract changes. Keep one authoritative description; reference prompt/configuration files rather than copying them into documentation.
- Unimplemented ideas belong in worklog until adopted as an explicit design proposal. Clearly distinguish proposed behavior from implemented behavior in any adopted proposal.
- Keep reusable fixtures in their existing test/tool locations and stable source evidence in `docs/reference/`; these are not disposable worklog.

## Design boundaries

Follow [runtime architecture](docs/runtime-architecture.md): workflow owns scheduling and commit policy, components own business contracts, inference and storage remain business-neutral. Represent behavior-affecting semantics explicitly; do not recover them by scanning prompts or diagnostic labels.
