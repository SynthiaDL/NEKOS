//! Unified short identifiers and selector resolution for sessions, turns, and attempts.
use thiserror::Error;

/// Extract the last 8 random hex characters from a UUID string.
pub fn short_id(id: &str) -> &str {
    id.char_indices()
        .rev()
        .nth(7)
        .map_or(id, |(idx, _)| &id[idx..])
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ResolveError {
    #[error("未找到匹配项: {0:?}")]
    NotFound(String),
    #[error("标识符存在歧义 {selector:?}: 匹配到多个候选 [{}]", matches.join(", "))]
    Ambiguous {
        selector: String,
        matches: Vec<String>,
    },
}

/// Resolve a selector against candidates:
/// 1. Exact full match priority
/// 2. Unique prefix match or unique suffix match
/// 3. Multiple matches report ambiguous error
pub fn resolve_identifier<'a, T>(
    candidates: &'a [T],
    selector: &str,
    id_fn: impl Fn(&'a T) -> &'a str,
) -> Result<&'a T, ResolveError> {
    let selector = selector.trim();
    if selector.is_empty() {
        return Err(ResolveError::NotFound(String::new()));
    }
    // 1. Exact full match priority
    for item in candidates {
        if id_fn(item) == selector {
            return Ok(item);
        }
    }
    // 2. Prefix or suffix match
    let mut matches = Vec::new();
    for item in candidates {
        let id = id_fn(item);
        if id.starts_with(selector) || id.ends_with(selector) {
            matches.push(item);
        }
    }
    match matches.len() {
        0 => Err(ResolveError::NotFound(selector.to_owned())),
        1 => Ok(matches[0]),
        _ => Err(ResolveError::Ambiguous {
            selector: selector.to_owned(),
            matches: matches
                .into_iter()
                .map(|item| id_fn(item).to_owned())
                .collect(),
        }),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum TurnSelection<'a, T> {
    Empty,
    Turn(&'a T),
}

/// Resolve a turn selector against a turn list:
/// Supports 1-based turn sequence (`1..=len`), explicit `#<seq>`, `0` / `#0` (empty fork),
/// or UUID short selector.
pub fn resolve_turn<'a, T>(
    turns: &'a [T],
    selector: &str,
    id_fn: impl Fn(&'a T) -> &'a str,
) -> Result<TurnSelection<'a, T>, anyhow::Error> {
    let trimmed = selector.trim();
    if trimmed == "0" || trimmed == "#0" {
        return Ok(TurnSelection::Empty);
    }
    if let Some(num_str) = trimmed.strip_prefix('#') {
        let seq = num_str.parse::<usize>()?;
        if seq == 0 {
            return Ok(TurnSelection::Empty);
        }
        if seq <= turns.len() {
            return Ok(TurnSelection::Turn(&turns[seq - 1]));
        }
        anyhow::bail!("回合序号超出范围: {seq}（有效范围: 1..={}）", turns.len());
    }
    if !trimmed.starts_with('0')
        && let Ok(seq) = trimmed.parse::<usize>()
    {
        if seq <= turns.len() {
            return Ok(TurnSelection::Turn(&turns[seq - 1]));
        }
        match resolve_identifier(turns, trimmed, &id_fn) {
            Ok(matched) => return Ok(TurnSelection::Turn(matched)),
            Err(err @ ResolveError::Ambiguous { .. }) => return Err(err.into()),
            Err(ResolveError::NotFound(_)) => {
                anyhow::bail!("回合序号超出范围: {seq}（有效范围: 1..={}）", turns.len());
            }
        }
    }
    let matched = resolve_identifier(turns, trimmed, id_fn)?;
    Ok(TurnSelection::Turn(matched))
}

#[cfg(test)]
mod tests {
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
}
