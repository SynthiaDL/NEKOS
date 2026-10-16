//! Balance steps of the review pipeline: cached recognition, relation sign gate, decisions.
use crate::Result;
use crate::balance::{Config, Label, Request};
use crate::inference::{ContextKind, LogicalContext};
use crate::llm::{CallInput, InputPart, ModelContent};
use crate::role_client::{CorrectorClient, CorrectorOutput, WriterClient};
use crate::runtime_types::{AuditResult, ContextDraft};
use std::collections::{BTreeMap, BTreeSet};

use super::review::{ReviewPipeline, logical_authority};

/// Recognition lane; also selects the `balance` field of the audit schema.
const LANE: &str = "audit:balance";

/// Committed turns of the horizon, oldest first, with whatever labels are already cached.
pub(super) struct History {
    pub(super) turn_ids: Vec<String>,
    pub(super) cached: BTreeMap<String, Vec<Label>>,
    /// Speech of horizon turns without cached labels, recognized alongside the draft.
    pub(super) missing: Request,
    missing_turns: Vec<String>,
}
impl History {
    /// Merge a backfill recognition; turns without any listed speaker are stored as empty.
    pub(super) fn complete(
        &mut self,
        mut labels: BTreeMap<String, Vec<Label>>,
    ) -> BTreeMap<String, Vec<Label>> {
        for turn in &self.missing_turns {
            labels.entry(turn.clone()).or_default();
        }
        self.cached.extend(labels.clone());
        labels
    }
    pub(super) fn labels(&self) -> Vec<Vec<Label>> {
        self.turn_ids
            .iter()
            .filter_map(|id| self.cached.get(id).cloned())
            .collect()
    }
}

/// Recognition context shared by backfill and candidate calls.
pub(super) struct Recognizer<'a> {
    pub(super) context: &'a ContextDraft,
    pub(super) instructions: &'a str,
    pub(super) request_id: &'a str,
    pub(super) attempt_id: &'a str,
    pub(super) cache_prefix: &'a str,
    pub(super) recent_history: &'a str,
    pub(super) window_turns: usize,
}

impl<W: WriterClient, C: CorrectorClient> ReviewPipeline<'_, W, C> {
    pub(super) async fn balance_history(
        &self,
        context: &ContextDraft,
        config: &Config,
    ) -> Result<History> {
        let start = context
            .transcript
            .len()
            .saturating_sub(config.horizon_turns);
        let horizon = &context.transcript[start..];
        let turn_ids: Vec<String> = horizon.iter().map(|t| t.turn.id.clone()).collect();
        let cached = self
            .storage
            .balance_labels(&config.version, &turn_ids)
            .await?;
        let mut missing = Request::default();
        let mut missing_turns = Vec::new();
        for turn in horizon.iter().filter(|t| !cached.contains_key(&t.turn.id)) {
            missing_turns.push(turn.turn.id.clone());
            for speech in config
                .catalog
                .speeches(&turn.narrative, &context.session.player_character)
            {
                missing.items.push((Some(turn.turn.id.clone()), speech));
            }
        }
        Ok(History {
            turn_ids,
            cached,
            missing,
            missing_turns,
        })
    }

    /// Recognize `request`; `shared` carries the candidate for candidate recognition.
    pub(super) async fn recognize(
        &self,
        r: &Recognizer<'_>,
        config: &Config,
        shared: &str,
        request: &Request,
    ) -> Result<(
        CorrectorOutput<AuditResult>,
        BTreeMap<String, Vec<Label>>,
        Vec<Label>,
    )> {
        let output = self
            .corrector
            .audit_context(
                r.instructions,
                &config.catalog.recognition_question(),
                &LogicalContext {
                    input_binding: crate::inference::InputBinding::Whole,
                    authority: Some(logical_authority(
                        r.context,
                        r.attempt_id,
                        r.request_id,
                        LANE,
                        false,
                        r.window_turns,
                    )),
                    kind: ContextKind::Snapshot,
                    fixed: vec![ModelContent::user_text(r.cache_prefix)],
                    history: vec![ModelContent::user_text(r.recent_history)],
                    input: CallInput::Parts(vec![
                        InputPart::cached(shared),
                        InputPart::text(&request.input()?),
                    ]),
                },
            )
            .await?;
        let recognition = output.value.balance.clone().ok_or_else(|| {
            crate::Error::InvalidModelOutput("balance recognition returned no labels".into())
        })?;
        let (turns, candidate) = request.labels(&recognition, &config.catalog)?;
        Ok((output, turns, candidate))
    }

    /// Ask whether the drawn relation sign has a natural landing in this draft.
    pub(super) async fn balance_gate(
        &self,
        r: &Recognizer<'_>,
        question: &str,
        shared: &str,
    ) -> Result<CorrectorOutput<AuditResult>> {
        self.corrector
            .audit_context(
                r.instructions,
                question,
                &LogicalContext {
                    input_binding: crate::inference::InputBinding::Whole,
                    authority: Some(logical_authority(
                        r.context,
                        r.attempt_id,
                        r.request_id,
                        "audit:balance_gate",
                        false,
                        r.window_turns,
                    )),
                    kind: ContextKind::Snapshot,
                    fixed: vec![ModelContent::user_text(r.cache_prefix)],
                    history: vec![ModelContent::user_text(r.recent_history)],
                    input: CallInput::Parts(vec![
                        InputPart::cached(shared),
                        InputPart::text(crate::model_input::audit_input()),
                    ]),
                },
            )
            .await
    }
}

/// NPCs given a new drama direction for the turn being written; they get no relation sign.
pub(super) fn newly_directed(
    world: Option<&crate::world::WorldState>,
    turn: usize,
) -> BTreeSet<String> {
    let Some(brief) = world
        .and_then(|w| w.drama.as_ref())
        .map(|d| d.writer_brief(turn))
    else {
        return BTreeSet::new();
    };
    brief["directions_by_actor"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| d["new"] == true)
        .filter_map(|d| d["actor"].as_str().map(str::to_owned))
        .collect()
}
