# NEKOS MVP Technical Design v2

## 1. Turn pipeline

```text
Session + Scene + shared character guide + supplemental facts
                  + timestamped transcript + user input
                            │
                            ▼
                    Gemini Writer draft
                            │
          first audit ──────┤ warm OpenAI prompt cache
                            ▼
              three parallel specialist audits
                            │
               no repair ───┴─── repair required
                    │                 │
                    │   deterministic merge → one Writer revision
                    │                 │
                    │          targeted verification
                    └────────────┬────┘
                                 ▼
                       atomic gameplay commit
```

The Writer owns scene composition and character performance. The Corrector does not generate an alternative story; it detects material defects and verifies the resulting repair. The runtime groups only the failing audit texts without model rewriting. There is at most one revision.

The four bundled audits cover: continuity and default-world reality; identity/relationship/duty/trigger severity; over-frequency of conspicuous character signatures; ensemble handoffs, evidence-grounded shop decisions, and player ownership.

## 2. Writer output and options

With suggestions disabled, structured output is exactly:

```text
elapsed_minutes: u32
narrative: string
```

When enabled in prompt config it additionally contains `options: [{ label, input }]`. Disabled options are absent from both schema and prompt, not merely discarded afterward.

The player character is session-persistent. A Writer result containing a line beginning with `<player>：` is rejected before correction or commit.

## 3. Context and Writer caching

Gemini normally receives an explicit cache:

```text
cached prefix = Writer system prompt
              + player/session supplemental facts
              + immutable scene context
              + committed transcript through anchor

dynamic tail = committed transcript after anchor
             + current time
             + current user input
             + optional revision draft/instructions
```

The cache is tied to session, Writer model, and a fingerprint of Writer instructions/player/supplemental facts/scene. It has a sliding one-hour TTL. The runtime renews it near expiry and rolls the anchor to the latest committed turn when the uncached tail reaches the configured threshold. If cache creation is unavailable, the runtime sends the same system instruction and complete prefix inline, allowing Gemini implicit caching to apply. A failed renewal does not interrupt a turn while the existing cache remains valid. Provider cache failures are logged and persisted as diagnostic stages; local storage failures still abort rather than being hidden by the fallback.

Corrector calls receive the full committed context, current input, and Writer candidate. A stable OpenAI prompt cache key is reused within the session.

## 4. Time and persistence

The Writer chooses only elapsed whole minutes. The runtime adds that value to the current RFC 3339 timestamp. A revised Writer result is the final result, including elapsed minutes.

Diagnostic data and gameplay data have separate commit semantics:

- `generation_attempts`, `generation_stages`, and `writer_caches` persist operational history, including failed attempts.
- `turns`, `narrative_outputs`, and `session_last_turns` change only after every required stage succeeds.
- Final gameplay commit uses an SQLite `IMMEDIATE` transaction and rechecks the parent turn. Concurrent generations from one parent cannot both advance the session.

## 5. Scenes, forks, and search

Scenes remain immutable starting contexts. Forking before turn T creates a new session whose boundary is T's predecessor and inherits session supplemental facts, scene, player, transcript, and boundary time. Search remains a literal substring scan confined to the selected parent chain.

## 6. Deferred work

This revision intentionally does not implement event entropy, automatic multi-scene expansion, derived world state, retrieval, transcript compaction, or background scheduled events. Candidate options are supported but disabled by default.
