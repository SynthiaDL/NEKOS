# Corrector–Writer Live Evaluation — 2026-09-08

> Historical note: this evaluation predates the synthesis ablation. The current runtime deterministically groups only failing audit texts and sends that same bundle to Writer revision and Corrector verification; the synthesis measurements below describe the earlier implementation.

## Configuration

- Writer: `gemini-3.8-flash`
- Corrector: `gpt-5.6-sol`, medium reasoning effort
- Candidate options disabled
- Gemini explicit context cache required
- Shared post-Vol. 4 character guide prepended to both model roles

The test scene asked Cinnamon and Shigure to propose a destination for a shared day off. It was selected to exercise Cinnamon's form of address and signature-trigger frequency, Shigure's low-stimulus brocon behavior, ensemble handoffs, revision, and cache reuse.

## Result

The full pipeline completed successfully: Writer draft, four specialist audits, synthesis, one Writer revision, targeted verification, and atomic commit.

The shared guide was observably active:

- Cinnamon addressed Kashou as `嘉祥少爷`, not `哥哥`.
- Shigure proposed a sibling-themed outing and requested hand-holding, but did not produce a nosebleed, lose the ability to act, or enter the highest breakdown mode merely because of her own proposal.
- Shigure then returned to a practical group itinerary, preserving the difference between self-initiated brocon behavior and an unexpected intimate response from Kashou.

## Problems found in the draft

The four audits found three concrete issues:

1. The scene began after breakfast, but Azuki was still eating her last bite of toast. The continuity audit correctly treated this as a local state contradiction.
2. Cinnamon turned a plain question about where to go into two consecutive sexualized elaborations. The character-trigger and signature-frequency audits independently identified the missing trigger and the repeated escalation after Maple had already interrupted her.
3. Coconut asked Cinnamon what place she meant, but Cinnamon ignored the question and handed the choice back to Kashou. The ensemble audit correctly identified a broken handoff rather than judging the scene by speaker count.

The synthesized repair preserved the valid group structure and changed only those areas. Gemini's revision gave Cinnamon a concrete botanical-garden proposal, reduced the sexual association to one mild joke, answered Coconut's follow-up, and changed Azuki's toast action to an after-breakfast cup action. Verification passed.

## Cache observations

Gemini explicit caching behaved as intended:

- Cache creation stored 8,294 tokens.
- Initial Writer draft: 8,405 input tokens, 8,294 cached.
- Writer revision: 9,634 input tokens, 8,294 cached.

OpenAI automatic prompt caching worked across the four audit calls:

- The first audit warmed the prefix.
- Each of the next three audits reported 10,366 cached input tokens out of roughly 11,500 input tokens.

The synthesis and verification calls initially reported zero cached tokens even though they reused the same `prompt_cache_key` and shared textual prefix. Their Structured Output schemas differed from the audit schema. The runtime was therefore changed to use one common `outcome`/`content` wire schema and one schema name for audits, synthesis, and verification.

A focused paid test then called audit, synthesis, and verification sequentially with that unified schema:

- Audit: 10,439 input tokens, 0 cached.
- Synthesis: 10,433 input tokens, 10,411 cached.
- Verification: 10,432 input tokens, 10,411 cached.

This confirms that changing the Structured Output schema was breaking cross-stage cache reuse. The unified wire schema fixes the issue while the runtime continues mapping results into the stage-specific internal types.

## Remaining observations

- The Writer still tends to overexpress Cinnamon on the first draft. The Corrector caught it in this sample, supporting the architecture's premise that generation style and long-context correction should remain separate.
- Shigure's practical follow-up remains somewhat elaborate, but it is grounded in her planning role and did not replace the final choice, which remained with Kashou.
- The shared guide is now the authoritative bundled baseline. Session `:canon` data should be treated as supplemental context rather than a second copy of the core cast definition.

## Post-synthesis-ablation live check

After synthesis was removed, both paid tests passed.

The end-to-end test completed through Writer draft and four passing audits without a revision:

- Gemini cache: 8,252 of 8,356 Writer input tokens cached.
- First OpenAI audit: 11,321 input tokens, cold.
- Remaining audits: 10,311 cached input tokens each.
- No gameplay data was written outside the test's temporary database.

The focused audit-to-verification cache test reported:

- Audit: 10,339 input tokens, cold.
- Verification: 10,332 input tokens, 10,311 cached.

This confirms that removing the synthesis outcome did not break the common OpenAI schema or cross-stage cache reuse. It did not live-exercise deterministic repair aggregation because every audit passed; that path is covered locally by an invariant test which checks that only failing audits are included and their configured order is preserved.

The generated scene also exposed two evaluation weaknesses. Cinnamon produced a sexualized association during an ordinary destination discussion by first inventing its own intimate imagery; both trigger and frequency audits accepted that self-created premise as sufficient stimulus. The ensemble audit also accepted a sequence in which nearly every present character supplied one destination-related contribution, even though parts of it remain close to round-robin answering. These are Corrector false-negative candidates for a later targeted live eval, not runtime failures.
