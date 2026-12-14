use super::{PROMPT_BLOAT_EXTRA_TOKENS, prompt_bloat_threshold};

#[test]
fn prompt_bloat_threshold_handles_normal_and_saturating_bounds() {
    assert_eq!(prompt_bloat_threshold(0), PROMPT_BLOAT_EXTRA_TOKENS);
    assert_eq!(prompt_bloat_threshold(10_000), 12_000 + PROMPT_BLOAT_EXTRA_TOKENS);
    assert_eq!(prompt_bloat_threshold(u64::MAX), u64::MAX);
}
