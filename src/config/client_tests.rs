use super::*;
use crate::config::LlmBackendsConfig;
use nekos_contracts::backend::CacheStrategyKind;
use strum::VariantArray;

#[test]
fn backend_kind_and_backends_config_expose_unified_cache_strategy() {
    for &kind in BackendKind::VARIANTS {
        let expected = match kind {
            BackendKind::CodexAppServer | BackendKind::Antigravity => {
                CacheStrategyKind::ExplicitCrossSession
            }
            BackendKind::ClaudeCode => CacheStrategyKind::SingleSessionOnly,
        };
        assert_eq!(kind.cache_strategy(), expected);
        assert_eq!(LlmBackendsConfig::cache_strategy(kind), expected);
    }
}
