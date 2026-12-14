use super::CacheStrategyKind;
use crate::persistence::DocumentError;

#[test]
fn cache_strategy_decode_accepts_active_variants_and_rejects_legacy_implicit() {
    assert_eq!(
        CacheStrategyKind::decode("explicit_cross_session").unwrap(),
        CacheStrategyKind::ExplicitCrossSession
    );
    assert_eq!(
        CacheStrategyKind::decode("single_session_only").unwrap(),
        CacheStrategyKind::SingleSessionOnly
    );
    assert!(matches!(
        CacheStrategyKind::decode("implicit_cross_session"),
        Err(DocumentError::InvalidStoredDocument(_))
    ));
    assert!(matches!(
        CacheStrategyKind::decode("unknown"),
        Err(DocumentError::InvalidStoredDocument(_))
    ));
}
