//! Shared story context and invocation identity; capabilities choose their own inputs.
pub mod persistence;

use nekos_contracts::persistence::{ArchivedTurn, Session};
use nekos_inference::Authority;
use nekos_inference::ContextKind;
use nekos_inference::LogicalContext;
use nekos_inference::types::CallInput;
use nekos_inference::types::ModelContent;
use serde::Deserialize;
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
        history: HistorySelection,
        input: CallInput,
    ) -> LogicalContext {
        LogicalContext {
            input_binding: nekos_inference::InputBinding::Whole,
            authority: Some(logical_authority(
                self.context,
                self.attempt_id,
                self.request_id,
                lane,
                history,
            )),
            kind: ContextKind::Snapshot,
            base_scope: None,
            fixed: vec![ModelContent::user_text(context_cache_prefix(self.context))],
            history: vec![ModelContent::user_text(history.render(self.context))],
            input,
        }
    }
    pub fn snapshot_with_base_scope(
        &self,
        lane: &str,
        history: HistorySelection,
        base_scope: &str,
        input: CallInput,
    ) -> LogicalContext {
        LogicalContext {
            input_binding: nekos_inference::InputBinding::Whole,
            authority: Some(logical_authority(
                self.context,
                self.attempt_id,
                self.request_id,
                lane,
                history,
            )),
            kind: ContextKind::Snapshot,
            base_scope: Some(
                serde_json::to_string(&(base_scope, history))
                    .expect("serializable base history selection"),
            ),
            fixed: vec![ModelContent::user_text(context_cache_prefix(self.context))],
            history: history.render_items(self.context),
            input,
        }
    }
}
/// Selection of committed transcript only; each function owns its selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistorySelection {
    Full,
    Recent { turns: usize },
}
/// Optional shared ephemeral fork base scope for backends supporting base-thread reuse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EphemeralBaseScope {
    None,
    Shared(String),
}
impl EphemeralBaseScope {
    pub fn as_option(&self) -> Option<&str> {
        match self {
            Self::None => None,
            Self::Shared(scope) => Some(scope.as_str()),
        }
    }
    pub fn as_str(&self) -> &str {
        match self {
            Self::None => "none",
            Self::Shared(scope) => scope.as_str(),
        }
    }
}
impl serde::Serialize for EphemeralBaseScope {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}
impl<'de> Deserialize<'de> for EphemeralBaseScope {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        if raw == "none" {
            return Ok(Self::None);
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed != raw {
            return Err(serde::de::Error::custom(
                "ephemeral_base_scope must be \"none\" or a non-empty trimmed scope name",
            ));
        }
        Ok(Self::Shared(raw))
    }
}
impl serde::Serialize for HistorySelection {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Self::Full => serializer.serialize_str("full"),
            Self::Recent { turns } => serializer
                .serialize_u64(u64::try_from(*turns).expect("history turn count fits in u64")),
        }
    }
}
impl<'de> Deserialize<'de> for HistorySelection {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        const EXPECTED: &str = "history selection must be \"full\" or an integer in 1..=1000";
        struct HistorySelectionVisitor;
        impl<'de> serde::de::Visitor<'de> for HistorySelectionVisitor {
            type Value = HistorySelection;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("\"full\" or an integer in 1..=1000")
            }

            fn visit_str<E: serde::de::Error>(
                self,
                value: &str,
            ) -> std::result::Result<Self::Value, E> {
                if value == "full" {
                    Ok(HistorySelection::Full)
                } else {
                    Err(E::custom(EXPECTED))
                }
            }

            fn visit_u64<E: serde::de::Error>(
                self,
                value: u64,
            ) -> std::result::Result<Self::Value, E> {
                match usize::try_from(value) {
                    Ok(turns) if (1..=1000).contains(&turns) => {
                        Ok(HistorySelection::Recent { turns })
                    }
                    _ => Err(E::custom(EXPECTED)),
                }
            }

            fn visit_i64<E: serde::de::Error>(
                self,
                value: i64,
            ) -> std::result::Result<Self::Value, E> {
                match u64::try_from(value) {
                    Ok(unsigned) => self.visit_u64(unsigned),
                    Err(_) => Err(E::custom(EXPECTED)),
                }
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                while map
                    .next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?
                    .is_some()
                {}
                Err(serde::de::Error::custom(EXPECTED))
            }
        }
        deserializer.deserialize_any(HistorySelectionVisitor)
    }
}
pub fn recent_slice<T>(items: &[T], limit: usize) -> &[T] {
    &items[items.len().saturating_sub(limit)..]
}

impl HistorySelection {
    pub fn is_valid(self) -> bool {
        match self {
            Self::Full => true,
            Self::Recent { turns } => turns > 0 && turns <= 1000,
        }
    }
    pub fn start_index(self, history_len: usize) -> usize {
        match self {
            Self::Full => 0,
            Self::Recent { turns } => history_len.saturating_sub(turns),
        }
    }
    pub fn select<T>(self, history: &[T]) -> &[T] {
        match self {
            Self::Full => history,
            Self::Recent { turns } => recent_slice(history, turns),
        }
    }
}

pub fn context_cache_prefix(context: &StoryContext) -> String {
    let mut output = String::new();
    output.push_str("## 主控人物\n\n");
    output.push_str(&context.session.player_character);
    output.push_str("\n\n## 场景前情\n\n");
    output.push_str(or_none(&context.scene_context));
    output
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
            "\n### 时间：{}\n\n用户：\n{}\n\n场景：\n{}\n",
            entry.turn.end_time, entry.turn.user_input, entry.narrative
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

pub(crate) fn logical_authority(
    context: &StoryContext,
    attempt_id: &str,
    request_id: &str,
    lane: &str,
    history: HistorySelection,
) -> Authority {
    authority_for_turn_ids(
        context,
        attempt_id,
        request_id,
        lane,
        history
            .select(&context.transcript)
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

impl HistorySelection {
    pub fn render(self, context: &crate::components::context::StoryContext) -> String {
        match self {
            Self::Full => crate::components::context::render_transcript_prefix(
                context,
                context.transcript.len(),
            ),
            Self::Recent { turns } => {
                crate::components::context::recent_transcript_input(context, turns)
            }
        }
    }
    pub fn render_items(
        self,
        context: &crate::components::context::StoryContext,
    ) -> Vec<ModelContent> {
        let heading = match self {
            Self::Full => "## 对话记录\n",
            Self::Recent { .. } => "\n\n## 最近已提交对话记录\n",
        };
        // One item per committed turn keeps the empty history and growing windows
        // exact prefixes. Evicting a turn from a recent window still breaks reuse.
        self.select(&context.transcript)
            .iter()
            .enumerate()
            .map(|(index, turn)| {
                let mut item = String::new();
                if index == 0 {
                    item.push_str(heading);
                }
                append_transcript(&mut item, std::slice::from_ref(turn));
                ModelContent::user_text(item)
            })
            .collect()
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
    use super::HistorySelection;
    use serde_json::json;

    #[test]
    fn history_selection_rejects_invalid_values_without_untagged_enum_leaks() {
        assert_eq!(
            serde_json::from_value::<HistorySelection>(json!("full")).unwrap(),
            HistorySelection::Full
        );
        assert_eq!(
            serde_json::from_value::<HistorySelection>(json!(1000)).unwrap(),
            HistorySelection::Recent { turns: 1000 }
        );
        for bad in [
            json!(0),
            json!(-1),
            json!(1001),
            json!("0"),
            json!("recent"),
            json!({"mode": "full"}),
            json!(false),
        ] {
            let err = serde_json::from_value::<HistorySelection>(bad.clone())
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("\"full\" or an integer in 1..=1000"),
                "unexpected error for {bad}: {err}"
            );
            assert!(!err.contains("untagged enum"), "{err}");
        }
    }

    #[test]
    fn recent_slice_and_story_context_turn_helpers_cover_boundaries() {
        use super::{StoryContext, TranscriptTurn, recent_slice};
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
    }
}
