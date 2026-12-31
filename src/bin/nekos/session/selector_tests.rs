use super::*;

#[test]
fn short_id_extracts_last_8_characters() {
    assert_eq!(short_id("01932345-6789-7abc-def0-123456789abc"), "56789abc");
    assert_eq!(short_id("12345678"), "12345678");
    assert_eq!(short_id("abc"), "abc");
    assert_eq!(short_id("你好世界一二三四五六七八"), "一二三四五六七八");
    assert_eq!(short_id("猫娘abc"), "猫娘abc");
}

#[test]
fn resolve_identifier_prefers_exact_over_partial() {
    let candidates = vec!["abcdef", "def", "123abcdef456"];
    let resolved = resolve_identifier(&candidates, "def", |c| c).unwrap();
    assert_eq!(*resolved, "def");
}

#[test]
fn resolve_identifier_matches_unique_prefix_and_suffix() {
    let candidates = vec![
        "01932345-aaaa-bbbb-cccc-111122223333",
        "01932345-xxxx-yyyy-zzzz-444455556666",
    ];
    // Prefix match
    let by_prefix = resolve_identifier(&candidates, "01932345-xxxx", |c| c).unwrap();
    assert_eq!(*by_prefix, "01932345-xxxx-yyyy-zzzz-444455556666");

    // Suffix match (short_id)
    let by_suffix = resolve_identifier(&candidates, "22223333", |c| c).unwrap();
    assert_eq!(*by_suffix, "01932345-aaaa-bbbb-cccc-111122223333");
}

#[test]
fn resolve_identifier_detects_ambiguity() {
    let candidates = vec!["prefix_1_same", "prefix_2_same"];
    let err = resolve_identifier(&candidates, "same", |c| c).unwrap_err();
    assert!(matches!(err, ResolveError::Ambiguous { .. }));
    let err2 = resolve_identifier(&candidates, "prefix", |c| c).unwrap_err();
    assert!(matches!(err2, ResolveError::Ambiguous { .. }));
}

#[test]
fn resolve_identifier_not_found() {
    let candidates = vec!["alpha", "beta"];
    let err = resolve_identifier(&candidates, "gamma", |c| c).unwrap_err();
    assert_eq!(err, ResolveError::NotFound("gamma".to_string()));
}

#[test]
fn signed_zero_and_invalid_explicit_turns_never_select_a_turn() {
    let turns = ["turn-1", "turn-9999"];
    for invalid in [
        "+0",
        "+00",
        "#+0",
        "#",
        "#xyz",
        "#9999",
        "#18446744073709551616",
    ] {
        assert!(resolve_turn(&turns, invalid, |s| s).is_err(), "{invalid}");
        assert!(
            resolve_turn(&turns[..0], invalid, |s| s).is_err(),
            "{invalid}"
        );
    }
    assert_eq!(
        resolve_turn(&turns, "9999", |s| s).unwrap(),
        TurnSelection::Turn(&"turn-9999")
    );
}

#[test]
fn resolve_turn_supports_sequences_and_ids() {
    let turns = vec!["id-first-1111", "id-second-2222", "id-third-3333"];
    // 0 and #0
    assert_eq!(
        resolve_turn(&turns, "0", |t| t).unwrap(),
        TurnSelection::Empty
    );
    assert_eq!(
        resolve_turn(&turns, "#0", |t| t).unwrap(),
        TurnSelection::Empty
    );

    // Sequence numbers
    assert_eq!(
        resolve_turn(&turns, "1", |t| t).unwrap(),
        TurnSelection::Turn(&"id-first-1111")
    );
    assert_eq!(
        resolve_turn(&turns, "#2", |t| t).unwrap(),
        TurnSelection::Turn(&"id-second-2222")
    );
    assert_eq!(
        resolve_turn(&turns, "3", |t| t).unwrap(),
        TurnSelection::Turn(&"id-third-3333")
    );

    // Out of range sequence
    assert!(resolve_turn(&turns, "4", |t| t).is_err());
    assert!(resolve_turn(&turns, "#99", |t| t).is_err());

    // UUID suffix
    assert_eq!(
        resolve_turn(&turns, "2222", |t| t).unwrap(),
        TurnSelection::Turn(&"id-second-2222")
    );

    // Ambiguous numeric suffix beyond sequence length
    let ambiguous_turns = vec!["turn-1-9999", "turn-2-9999"];
    let amb_err = resolve_turn(&ambiguous_turns, "9999", |t| t).unwrap_err();
    assert!(matches!(
        amb_err.downcast_ref::<ResolveError>(),
        Some(ResolveError::Ambiguous { .. })
    ));

    // Leading-zero UUID suffix like "00000002" must resolve via ID suffix, not decimal sequence #2
    let turns_with_leading_zeros = vec![
        "01932345-aaaa-bbbb-cccc-00000001",
        "01932345-aaaa-bbbb-cccc-00000002",
        "01932345-aaaa-bbbb-cccc-00000003",
    ];
    assert_eq!(
        resolve_turn(&turns_with_leading_zeros, "00000002", |t| t).unwrap(),
        TurnSelection::Turn(&"01932345-aaaa-bbbb-cccc-00000002")
    );
    // If a leading-zero identifier does not exist, it fails as not found rather than resolving by index
    let mismatch_turns = vec!["id-first", "id-second"];
    assert!(resolve_turn(&mismatch_turns, "00000002", |t| t).is_err());
}
