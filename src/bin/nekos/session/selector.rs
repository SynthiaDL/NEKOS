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
    let explicit = trimmed.strip_prefix('#');
    let number = explicit.unwrap_or(trimmed);
    // A leading zero may be part of a short ID. An explicit #N never falls
    // back to ID matching, even when a suffix happens to match N.
    let decimal = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
    if explicit.is_none() && (!decimal || (number.starts_with('0') && number.len() > 1)) {
        return Ok(TurnSelection::Turn(resolve_identifier(
            turns, trimmed, id_fn,
        )?));
    }
    anyhow::ensure!(decimal, "回合序号无效: {trimmed}");
    let seq = number
        .parse::<usize>()
        .map_err(|_| anyhow::anyhow!("回合序号过大: {trimmed}"))?;
    if seq == 0 {
        return Ok(TurnSelection::Empty);
    }
    if let Some(turn) = turns.get(seq - 1) {
        return Ok(TurnSelection::Turn(turn));
    }
    if explicit.is_none() {
        match resolve_identifier(turns, trimmed, id_fn) {
            Ok(matched) => return Ok(TurnSelection::Turn(matched)),
            Err(err @ ResolveError::Ambiguous { .. }) => return Err(err.into()),
            Err(ResolveError::NotFound(_)) => {}
        }
    }
    anyhow::bail!("回合序号超出范围: {seq}（有效范围: 1..={}）", turns.len())
}

#[cfg(test)]
#[path = "selector_tests.rs"]
mod tests;
