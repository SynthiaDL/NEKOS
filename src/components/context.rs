//! Shared story context and invocation identity; capabilities choose their own inputs.
pub mod persistence;

use nekos_contracts::persistence::{ArchivedTurn, Session};
pub use nekos_inference::{
    Authority, CompactionPolicy, ContextKind, HistoryEntry, LogicalContext, MAX_RETAIN_TURNS,
    MIN_COMPACTION_LIMIT_TOKENS, PrefixScope, SnapshotIsolation,
};
use nekos_inference::types::{CallInput, ModelContent};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

#[derive(Clone, Copy)]
pub struct TurnContext<'a> {
    pub context: &'a StoryContext,
    pub input: &'a str,
    pub request_id: &'a str,
    pub attempt_id: &'a str,
}

impl<'a> TurnContext<'a> {
    pub fn new(
        context: &'a StoryContext,
        input: &'a str,
        request_id: &'a str,
        attempt_id: &'a str,
    ) -> Self {
        Self {
            context,
            input,
            request_id,
            attempt_id,
        }
    }

    pub fn snapshot(
        &self,
        lane: &str,
        history: HistoryPolicy,
        isolation: SnapshotIsolation,
        input: CallInput,
    ) -> LogicalContext {
        self.snapshot_with_prefix_scope(
            lane,
            history,
            PrefixScope::Private,
            isolation,
            None,
            input,
        )
    }

    pub fn snapshot_with_prefix_scope(
        &self,
        lane: &str,
        history: HistoryPolicy,
        prefix_scope: PrefixScope,
        isolation: SnapshotIsolation,
        required_from_entry_id: Option<String>,
        input: CallInput,
    ) -> LogicalContext {
        LogicalContext {
            input_binding: nekos_inference::InputBinding::Whole,
            authority: Some(full_logical_authority(
                self.context,
                self.attempt_id,
                self.request_id,
                lane,
            )),
            kind: ContextKind::Snapshot { isolation },
            prefix_scope,
            compaction: history.compaction_policy(),
            required_from_entry_id,
            fixed: snapshot_fixed_messages(self.context),
            history: render_history_entries(self.context),
            input,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HistoryPolicyKind {
    Full,
    Compact {
        compaction_limit: u64,
        retain_turns: usize,
    },
}

/// Explicit history compaction policy owned per function in TOML config.
///
/// ```compile_fail
/// use nekos::components::context::HistoryPolicy;
/// let _ = HistoryPolicy::Compact { compaction_limit: 0, retain_turns: 0 };
/// ```
///
/// ```compile_fail
/// use nekos::components::context::HistoryPolicy;
/// let _ = HistoryPolicy::Full;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryPolicy(HistoryPolicyKind);

impl HistoryPolicy {
    pub const fn full() -> Self {
        Self(HistoryPolicyKind::Full)
    }

    pub fn compact(
        compaction_limit: u64,
        retain_turns: usize,
    ) -> crate::components::error::Result<Self> {
        if compaction_limit < MIN_COMPACTION_LIMIT_TOKENS
            || !(1..=MAX_RETAIN_TURNS).contains(&retain_turns)
        {
            return Err(crate::components::error::Error::InvalidConfiguration(
                format!(
                    "history policy must be \"full\" or {{ compaction_limit >= {MIN_COMPACTION_LIMIT_TOKENS}, retain_turns in 1..={MAX_RETAIN_TURNS} }} (got compaction_limit={compaction_limit}, retain_turns={retain_turns})"
                ),
            ));
        }
        Ok(Self(HistoryPolicyKind::Compact {
            compaction_limit,
            retain_turns,
        }))
    }

    pub const fn is_full(self) -> bool {
        matches!(self.0, HistoryPolicyKind::Full)
    }

    pub fn compaction_policy(self) -> CompactionPolicy {
        match self.0 {
            HistoryPolicyKind::Full => CompactionPolicy::full(),
            HistoryPolicyKind::Compact {
                compaction_limit,
                retain_turns,
            } => CompactionPolicy::compact(compaction_limit, retain_turns)
                .expect("HistoryPolicy enforces identical compaction bounds"),
        }
    }

    pub const fn compaction_limit(self) -> Option<u64> {
        match self.0 {
            HistoryPolicyKind::Full => None,
            HistoryPolicyKind::Compact {
                compaction_limit, ..
            } => Some(compaction_limit),
        }
    }

    pub const fn retain_turns(self) -> Option<usize> {
        match self.0 {
            HistoryPolicyKind::Full => None,
            HistoryPolicyKind::Compact { retain_turns, .. } => Some(retain_turns),
        }
    }

    pub(crate) fn check_against_logical_window(
        self,
        logical_window: usize,
        label: &str,
    ) -> std::result::Result<(), String> {
        if let HistoryPolicyKind::Compact { retain_turns, .. } = self.0
            && retain_turns < logical_window
        {
            return Err(format!(
                "history.retain_turns ({retain_turns}) must be >= {label} ({logical_window})"
            ));
        }
        Ok(())
    }

    pub(crate) fn check_against_context_limit(
        self,
        error_tokens: u64,
    ) -> std::result::Result<(), String> {
        if let HistoryPolicyKind::Compact {
            compaction_limit, ..
        } = self.0
            && compaction_limit >= error_tokens
        {
            return Err(format!(
                "history.compaction_limit ({compaction_limit}) must be < context error threshold ({error_tokens})"
            ));
        }
        Ok(())
    }

    pub fn summary(self) -> String {
        match self.0 {
            HistoryPolicyKind::Full => "full".into(),
            HistoryPolicyKind::Compact {
                compaction_limit,
                retain_turns,
            } => format!("compact(limit={compaction_limit}, retain={retain_turns})"),
        }
    }
}

#[derive(Serialize)]
struct CompactPolicyWire {
    compaction_limit: u64,
    retain_turns: usize,
}

impl Serialize for HistoryPolicy {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        match self.0 {
            HistoryPolicyKind::Full => serializer.serialize_str("full"),
            HistoryPolicyKind::Compact {
                compaction_limit,
                retain_turns,
            } => CompactPolicyWire {
                compaction_limit,
                retain_turns,
            }
            .serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for HistoryPolicy {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        const EXPECTED: &str = "history policy must be \"full\" or { compaction_limit >= 1024, retain_turns in 1..=1000 }";
        struct HistoryPolicyVisitor;
        impl<'de> serde::de::Visitor<'de> for HistoryPolicyVisitor {
            type Value = HistoryPolicy;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str(EXPECTED)
            }

            fn visit_str<E: serde::de::Error>(
                self,
                value: &str,
            ) -> std::result::Result<Self::Value, E> {
                if value == "full" {
                    Ok(HistoryPolicy::full())
                } else {
                    Err(E::custom(EXPECTED))
                }
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut compaction_limit: Option<u64> = None;
                let mut retain_turns: Option<usize> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "compaction_limit" => {
                            if compaction_limit.is_some() {
                                return Err(serde::de::Error::duplicate_field("compaction_limit"));
                            }
                            compaction_limit = Some(map.next_value()?);
                        }
                        "retain_turns" => {
                            if retain_turns.is_some() {
                                return Err(serde::de::Error::duplicate_field("retain_turns"));
                            }
                            retain_turns = Some(map.next_value()?);
                        }
                        other => {
                            return Err(serde::de::Error::unknown_field(
                                other,
                                &["compaction_limit", "retain_turns"],
                            ));
                        }
                    }
                }
                let compaction_limit = compaction_limit
                    .ok_or_else(|| serde::de::Error::missing_field("compaction_limit"))?;
                let retain_turns =
                    retain_turns.ok_or_else(|| serde::de::Error::missing_field("retain_turns"))?;
                HistoryPolicy::compact(compaction_limit, retain_turns)
                    .map_err(|_| serde::de::Error::custom(EXPECTED))
            }
        }
        deserializer.deserialize_any(HistoryPolicyVisitor)
    }
}

pub fn recent_slice<T>(items: &[T], limit: usize) -> &[T] {
    &items[items.len().saturating_sub(limit)..]
}

pub fn context_cache_prefix(context: &StoryContext) -> String {
    let mut output = String::new();
    output.push_str("## 主控人物\n\n");
    output.push_str(&context.session.player_character);
    output.push_str("\n\n## 场景前情\n\n");
    output.push_str(or_none(&context.scene_context));
    output
}

pub fn snapshot_fixed_messages(context: &StoryContext) -> Vec<ModelContent> {
    let mut fixed = context_cache_prefix(context);
    fixed.push_str("\n\n## 已提交对话记录\n");
    vec![ModelContent::user_text(fixed)]
}

pub fn render_history_entry(entry: &TranscriptTurn) -> HistoryEntry {
    let mut text = String::new();
    append_transcript(&mut text, std::slice::from_ref(entry));
    HistoryEntry::user_text(entry.turn.id.clone(), text)
}

pub fn render_history_entries(context: &StoryContext) -> Vec<HistoryEntry> {
    context
        .transcript
        .iter()
        .map(render_history_entry)
        .collect()
}

pub fn render_transcript_prefix(context: &StoryContext, end_index_exclusive: usize) -> String {
    let mut output = String::new();
    output.push_str("\n\n## 已提交对话记录\n");
    append_transcript(&mut output, &context.transcript[..end_index_exclusive]);
    output
}

pub fn recent_transcript_input(context: &StoryContext, turns: usize) -> String {
    let mut output = String::from("\n\n## 最近已提交对话记录\n");
    append_transcript(&mut output, recent_slice(&context.transcript, turns));
    output
}

pub(crate) fn append_transcript(output: &mut String, entries: &[TranscriptTurn]) {
    if entries.is_empty() {
        output.push_str("\n（无）\n");
        return;
    }
    for entry in entries {
        let _ = write!(
            output,
            "\n### Turn {} | 时间：{}\n\n用户：\n{}\n\n场景：\n{}\n",
            entry.turn.turn_sequence, entry.turn.end_time, entry.turn.user_input, entry.narrative
        );
    }
}

fn or_none(value: &str) -> &str {
    if value.trim().is_empty() {
        "（无）"
    } else {
        value
    }
}

pub(crate) fn full_logical_authority(
    context: &StoryContext,
    attempt_id: &str,
    request_id: &str,
    lane: &str,
) -> Authority {
    authority_for_turn_ids(
        context,
        attempt_id,
        request_id,
        lane,
        context
            .transcript
            .iter()
            .map(|e| e.turn.id.clone())
            .collect(),
    )
}

pub(crate) fn authority_for_turn_ids(
    context: &StoryContext,
    attempt_id: &str,
    request_id: &str,
    lane: &str,
    committed_turn_ids: Vec<String>,
) -> Authority {
    Authority {
        session_id: context.session.id.clone(),
        attempt_id: Some(attempt_id.into()),
        request_id: request_id.into(),
        lane: lane.into(),
        parent_turn_id: context.session.last_turn_id.clone(),
        context_revision: context.session.context_revision,
        committed_turn_ids,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TranscriptTurn {
    pub turn: ArchivedTurn,
    pub narrative: String,
}

/// Committed story history, scene background, time, and session metadata shared by components.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct StoryContext {
    pub session: Session,
    pub current_time: String,
    pub scene_context: String,
    pub transcript: Vec<TranscriptTurn>,
}

impl StoryContext {
    pub fn require_player(&self) -> crate::components::error::Result<()> {
        if self.session.player_character.trim().is_empty() {
            return Err(crate::components::error::Error::MissingPlayerCharacter);
        }
        Ok(())
    }

    pub fn next_turn_sequence(&self) -> u64 {
        self.transcript
            .last()
            .map_or(1, |entry| entry.turn.turn_sequence + 1)
    }

    pub fn next_turn_number(&self) -> usize {
        self.transcript.len() + 1
    }

    pub fn committed_evidence(
        &self,
    ) -> std::result::Result<Vec<(usize, &str)>, nekos_contracts::persistence::DocumentError> {
        self.transcript
            .iter()
            .map(|t| Ok((t.turn.turn_number()?, t.narrative.as_str())))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::HistoryPolicy;
    use serde_json::json;

    #[test]
    fn history_policy_rejects_invalid_values_without_untagged_enum_leaks() {
        assert_eq!(
            serde_json::from_value::<HistoryPolicy>(json!("full")).unwrap(),
            HistoryPolicy::full()
        );
        assert!(HistoryPolicy::full().is_full());
        let compact = serde_json::from_value::<HistoryPolicy>(json!({
            "compaction_limit": 60000,
            "retain_turns": 8
        }))
        .unwrap();
        assert_eq!(compact, HistoryPolicy::compact(60000, 8).unwrap());
        assert!(!compact.is_full());
        assert_eq!(compact.compaction_limit(), Some(60000));
        assert_eq!(compact.retain_turns(), Some(8));
        assert!(HistoryPolicy::compact(512, 8).is_err());
        assert!(HistoryPolicy::compact(60000, 0).is_err());
        assert!(HistoryPolicy::compact(60000, 1001).is_err());
        for bad in [
            json!(0),
            json!(8),
            json!("recent"),
            json!(false),
            json!({"compaction_limit": 512, "retain_turns": 8}),
            json!({"compaction_limit": 60000, "retain_turns": 0}),
            json!({"compaction_limit": 60000, "retain_turns": 1001}),
            json!({"compaction_limit": 60000}),
            json!({"retain_turns": 8}),
            json!({"compaction_limit": 60000, "retain_turns": 8, "extra": true}),
        ] {
            let err = serde_json::from_value::<HistoryPolicy>(bad.clone())
                .unwrap_err()
                .to_string();
            assert!(!err.contains("untagged enum"), "unexpected error for {bad}: {err}");
        }
    }

    #[test]
    fn recent_slice_and_story_context_turn_helpers_cover_boundaries() {
        use super::{StoryContext, TranscriptTurn, recent_slice, render_history_entries};
        use nekos_contracts::persistence::{ArchivedTurn, Session};

        assert_eq!(recent_slice::<i32>(&[], 0), &[] as &[i32]);
        assert_eq!(recent_slice::<i32>(&[], 5), &[] as &[i32]);
        assert_eq!(recent_slice(&[1, 2, 3], 0), &[] as &[i32]);
        assert_eq!(recent_slice(&[1, 2, 3], 2), &[2, 3]);
        assert_eq!(recent_slice(&[1, 2, 3], 3), &[1, 2, 3]);
        assert_eq!(recent_slice(&[1, 2, 3], 10), &[1, 2, 3]);

        let session: Session = serde_json::from_value(json!({
            "id": "s",
            "player_character": "p",
            "scene_id": null,
            "parent_session_id": null,
            "parent_session_last_turn_id": null,
            "last_turn_id": null,
            "context_revision": 0
        }))
        .unwrap();
        let mut ctx = StoryContext {
            session,
            scene_context: String::new(),
            current_time: "2026-10-01T08:00:00Z".into(),
            transcript: vec![],
        };
        assert_eq!(ctx.next_turn_sequence(), 1);
        assert_eq!(ctx.next_turn_number(), 1);
        assert!(ctx.committed_evidence().unwrap().is_empty());

        ctx.transcript.push(TranscriptTurn {
            turn: ArchivedTurn {
                id: "t1".into(),
                session_id: "s".into(),
                parent_turn_id: None,
                request_id: "r1".into(),
                turn_sequence: 1,
                user_input: "u1".into(),
                end_time: "2026-10-01T08:05:00Z".into(),
            },
            narrative: "n1".into(),
        });
        assert_eq!(ctx.next_turn_sequence(), 2);
        assert_eq!(ctx.next_turn_number(), 2);
        assert_eq!(ctx.committed_evidence().unwrap(), vec![(1, "n1")]);
        let entries = render_history_entries(&ctx);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, "t1");
        let rendered = entries[0].messages[0].parts[0]["text"].as_str().unwrap();
        assert!(rendered.contains("### Turn 1 | 时间：2026-10-01T08:05:00Z"));
    }
}
