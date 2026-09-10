# Runtime Invariants v2

## Model and correction

| ID | Invariant | Enforcement |
|---|---|---|
| MODEL-01 | Writer output contains elapsed minutes, narrative, and only when enabled, suggested inputs. | Two distinct strict schemas |
| MODEL-02 | Writer may not create a new dialogue block for the persistent player character. | `TurnDraft::validate` |
| MODEL-03 | Exactly four specialist audits run for every draft. | prompt validation + orchestrator |
| MODEL-04 | Any required repair is deterministically grouped by audit name, followed by at most one Writer revision and one targeted verification. | orchestrator control flow |
| MODEL-05 | A failed required stage or failed verification commits no gameplay state. | all calls precede gameplay transaction |
| MODEL-06 | Provider usage includes cached-input tokens when reported. | normalized `Usage` |

## Context and cache

| ID | Invariant | Enforcement |
|---|---|---|
| CACHE-01 | Writer generation prefers a Gemini explicit cache; if cache creation is unavailable, the identical stable prefix is sent inline. | orchestrator cache selection + `WriterClient::write` contract |
| CACHE-02 | Cache prefix and dynamic tail partition the committed transcript at one anchor without omission or duplication. | model-input builders + unit test |
| CACHE-03 | Cache identity changes with Writer prompt, player, session supplemental facts, scene, or Writer model. | SHA-256 fingerprint + storage query |
| CACHE-04 | Near-expiry caches renew; oversized tails create a new cache at the latest committed turn. | orchestrator cache policy |
| CACHE-05 | Cache creation failure falls back to a complete inline Writer request and is recorded as `cache_fallback`; no context is omitted. | orchestrator fallback + diagnostics |

## Transcript, time, and diagnostics

| ID | Invariant | Enforcement |
|---|---|---|
| TURN-01 | Successful turn atomically stores input, final narrative/options, usage, end time, and last-turn pointer. | SQLite `IMMEDIATE` transaction |
| TURN-02 | World time advances mechanically by final `elapsed_minutes`. | RFC 3339 parsing + `advance_time` |
| TURN-03 | Request ID is idempotent. | unique constraint + lookup |
| TURN-04 | A generation based on a stale parent cannot commit. | parent comparison inside transaction |
| DIAG-01 | Every attempted turn has an attempt record; completed model/cache stages retain output and usage. | diagnostic tables written before commit |
| DIAG-02 | Failed attempts remain inspectable but do not advance transcript or time. | separate diagnostic writes + failure status |

## World boundaries

| ID | Invariant | Enforcement |
|---|---|---|
| SCENE-01 | Scene is immutable starting context and not a synthetic turn. | scenes table/import API |
| PLAYER-01 | Session has a nonempty player character; forks inherit it. | creation validation + fork metadata |
| FORK-01 | `fork_before(T)` excludes T and its successors and restores boundary time. | parent-chain construction |
| SEARCH-01 | History search is literal and confined to the selected turn chain. | transcript scan |

## Semantic evals

Unit tests cannot establish character fidelity, trigger frequency, ensemble rhythm, natural-language ambiguity, or whether low-consequence invented detail is appropriate. The ignored `live_api` harness contains a full Writer/Corrector turn test and a separate Corrector cache test; persisted stage diagnostics support replay and prompt comparison.
