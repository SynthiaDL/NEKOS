# NEKOS Design Draft v2

NEKOS is a transcript-first persistent role-playing runtime. The user drives one character; a Writer continues the scene in the learned dramatic style, and a Corrector repairs only material continuity or characterization defects.

The earlier Simulator→Renderer split was inverted because natural dialogue, ensemble timing, and character voice are tightly coupled in generation. A restrictive logical Simulator tended to flatten group interaction, while a free Renderer undermined long-context authority. In v2 the generative model writes first. The long-context model then acts as a critic rather than a surrogate author.

Authority remains simple:

- user `[...]` text asserts world events;
- `*...*` denotes actions or emotion;
- attributed text is dialogue;
- the session player character is user-owned;
- the shared character guide, session supplemental facts, and committed transcript constrain future turns but are not rewritten by model output.

Compatible, low-consequence details may be invented as ordinary scene completion. The Corrector intervenes only when a defect materially conflicts with established character or session facts, committed context, default real-world behavior, player ownership, or a character's action direction. Ambiguous wording with at least one natural compatible reading passes without a suggestion; only mandatory repairs enter the Writer revision path.

Persistent history is append-only along a parent chain. Diagnostic model attempts are also persistent, but they are not world history: failed generations never move the session pointer or clock.

Explicit caching keeps the stable Writer prompt and old transcript prefix outside the per-turn tail. This is a runtime requirement, not an optimization fallback. Candidate options remain an optional schema/config feature and are off by default.

Deferred systems include event entropy, multi-scene focus selection, scheduled background events, semantic retrieval, and compaction. They should be added only after live Writer/Corrector traces show a concrete failure mode and an evaluable improvement.
