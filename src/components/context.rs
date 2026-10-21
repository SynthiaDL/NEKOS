//! Shared committed context and invocation identity; capabilities choose their own inputs.
use crate::contracts::persistence::{ArchivedTurn, Session};
use crate::inference::Authority;
use crate::inference::ContextKind;
use crate::inference::LogicalContext;
use crate::inference::types::CallInput;
use crate::inference::types::ModelContent;
use serde::Deserialize;
use std::fmt::Write as _;
#[derive(Clone, Copy)]
pub struct TurnContext<'a> {
    pub context: &'a CommittedContext,
    pub input: &'a str,
    pub request_id: &'a str,
    pub attempt_id: &'a str,
}
impl<'a> TurnContext<'a> {
    pub fn new(
        context: &'a CommittedContext,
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
            input_binding: crate::inference::InputBinding::Whole,
            authority: Some(logical_authority(
                self.context,
                self.attempt_id,
                self.request_id,
                lane,
                history,
            )),
            kind: ContextKind::Snapshot,
            fixed: vec![ModelContent::user_text(context_cache_prefix(self.context))],
            history: vec![ModelContent::user_text(history.render(self.context))],
            input,
        }
    }
}
/// Selection of committed transcript only; each function owns its selection.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
pub enum HistorySelection {
    Full,
    Recent { turns: usize },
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
        &history[self.start_index(history.len())..]
    }
}

pub fn context_cache_prefix(context: &CommittedContext) -> String {
    let mut output = String::new();
    output.push_str("## 主控人物\n\n");
    output.push_str(&context.session.player_character);
    output.push_str("\n\n## Session 追加设定（可选）\n\n");
    output.push_str(or_none(&context.character_canon));
    output.push_str("\n\n## 场景前情\n\n");
    output.push_str(or_none(&context.scene_context));
    output
}

pub fn render_transcript_prefix(context: &CommittedContext, end_index_exclusive: usize) -> String {
    let mut output = String::new();
    output.push_str("\n\n## 已提交对话记录\n");
    append_transcript(&mut output, &context.transcript[..end_index_exclusive]);
    output
}

pub fn recent_transcript_input(context: &CommittedContext, turns: usize) -> String {
    let start = context.transcript.len().saturating_sub(turns);
    let mut output = String::from("\n\n## 最近已提交对话记录\n");
    append_transcript(&mut output, &context.transcript[start..]);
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
    context: &CommittedContext,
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
    context: &CommittedContext,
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
    pub fn render(self, context: &crate::components::context::CommittedContext) -> String {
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
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TranscriptTurn {
    pub turn: ArchivedTurn,
    pub narrative: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CommittedContext {
    pub session: Session,
    pub current_time: String,
    pub scene_context: String,
    pub transcript: Vec<TranscriptTurn>,
    pub character_canon: String,
}

impl CommittedContext {
    pub fn require_player(&self) -> crate::components::error::Result<()> {
        if self.session.player_character.trim().is_empty() {
            return Err(crate::components::error::Error::MissingPlayerCharacter);
        }
        Ok(())
    }
}
