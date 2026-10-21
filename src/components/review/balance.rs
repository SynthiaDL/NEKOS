//! Cached speech recognition with its own input and result contract.
use crate::{
    Result,
    components::review::client::{BalanceClient, CorrectorOutput},
    domain::{
        balance::{Config, Label, Request},
        turns::CommittedContext,
    },
    inference::{
        ContextKind, LogicalContext,
        types::{CallInput, InputPart, ModelContent},
    },
    repository::Repository,
};
use std::collections::BTreeMap;

use super::context::logical_authority;
use crate::storage::Storage;

/// Diagnostic identity; task semantics are passed separately.
const LANE: &str = "audit:balance";

/// Committed turns of the horizon, oldest first, with whatever labels are already cached.
pub(crate) struct History {
    pub(crate) turn_ids: Vec<String>,
    pub(crate) cached: BTreeMap<String, Vec<Label>>,
    /// Speech of horizon turns without cached labels, recognized alongside the draft.
    pub(crate) missing: Request,
    missing_turns: Vec<String>,
}
impl History {
    /// Merge a backfill recognition; turns without any listed speaker are stored as empty.
    pub(crate) fn complete(
        &mut self,
        mut labels: BTreeMap<String, Vec<Label>>,
    ) -> BTreeMap<String, Vec<Label>> {
        for turn in &self.missing_turns {
            labels.entry(turn.clone()).or_default();
        }
        self.cached.extend(labels.clone());
        labels
    }
    pub(crate) fn labels(&self) -> Vec<Vec<Label>> {
        self.turn_ids
            .iter()
            .filter_map(|id| self.cached.get(id).cloned())
            .collect()
    }
}

/// Recognition context shared by backfill and candidate calls.
pub(crate) struct BalanceRecognitionContext<'a> {
    pub(crate) context: &'a CommittedContext,
    pub(crate) instructions: &'a str,
    pub(crate) request_id: &'a str,
    pub(crate) attempt_id: &'a str,
    pub(crate) cache_prefix: &'a str,
    pub(crate) recent_history: &'a str,
    pub(crate) window_turns: usize,
}

pub(crate) struct BalanceRecognition<'a> {
    pub(crate) storage: &'a Storage,
    pub(crate) corrector: &'a dyn BalanceClient,
}
/// Labels are valid only for the exact text that was recognized.
pub(crate) struct CandidateLabels {
    narrative: String,
    labels: Option<Vec<Label>>,
}
impl CandidateLabels {
    pub(crate) fn new(narrative: &str, labels: Vec<Label>, enabled: bool) -> Self {
        Self {
            narrative: narrative.into(),
            labels: enabled.then_some(labels),
        }
    }
    pub(crate) fn for_draft(
        self,
        draft: &crate::domain::narrative::TurnDraft,
    ) -> Option<Vec<Label>> {
        if self.narrative == draft.narrative {
            self.labels
        } else {
            None
        }
    }
}
pub(crate) struct BalanceRecognitionResult {
    pub(crate) diagnostics: CorrectorOutput<crate::domain::balance::Recognition>,
    pub(crate) turns: BTreeMap<String, Vec<Label>>,
    pub(crate) candidate: Vec<Label>,
}
impl BalanceRecognition<'_> {
    pub(crate) async fn balance_history(
        &self,
        context: &CommittedContext,
        config: &Config,
    ) -> Result<History> {
        let start = context
            .transcript
            .len()
            .saturating_sub(config.horizon_turns);
        let horizon = &context.transcript[start..];
        let turn_ids: Vec<String> = horizon.iter().map(|t| t.turn.id.clone()).collect();
        let cached = Repository::new(self.storage)
            .balance_labels(&config.recognition_fingerprint, &turn_ids)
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
    pub(crate) async fn recognize(
        &self,
        r: &BalanceRecognitionContext<'_>,
        config: &Config,
        shared: &str,
        request: &Request,
    ) -> Result<BalanceRecognitionResult> {
        let output = self
            .corrector
            .recognize_balance(
                &crate::components::prompt::render_player_character(
                    r.instructions,
                    &r.context.session.player_character,
                ),
                &config.catalog.recognition_question(),
                &LogicalContext {
                    input_binding: crate::inference::InputBinding::Whole,
                    authority: Some(logical_authority(
                        r.context,
                        r.attempt_id,
                        r.request_id,
                        LANE,
                        crate::components::review::config::HistorySelection::Recent {
                            turns: r.window_turns,
                        },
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
        let (turns, candidate) = request.labels(&output.value, &config.catalog)?;
        Ok(BalanceRecognitionResult {
            diagnostics: output,
            turns,
            candidate,
        })
    }
}
