//! Cached speech recognition with its own input and result contract.
pub mod persistence;
pub mod policy;

use crate::Result;
use crate::components::context::StoryContext;
use crate::components::expression_frequency::policy::Config;
use crate::components::expression_frequency::policy::Request;
use crate::inference::ContextKind;
use crate::inference::LogicalContext;
use crate::inference::types::CallInput;
use crate::inference::types::InputPart;
use crate::inference::types::ModelContent;
use crate::inference::types::StructuredClient;
pub use policy::Label;
use std::collections::BTreeMap;

use crate::components::context::{
    HistorySelection, TurnContext, context_cache_prefix, logical_authority, recent_transcript_input,
};
use crate::storage::Storage;
pub mod client;
pub mod config;

/// Diagnostic identity; task semantics are passed separately.
const LANE: &str = "audit:expression_frequency";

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
    pub(crate) fn completed_labels(
        &self,
        mut labels: BTreeMap<String, Vec<Label>>,
    ) -> BTreeMap<String, Vec<Label>> {
        for turn in &self.missing_turns {
            labels.entry(turn.clone()).or_default();
        }
        labels
    }
    pub(crate) fn labels(&self) -> Vec<&[Label]> {
        self.turn_ids
            .iter()
            .filter_map(|id| self.cached.get(id).map(Vec::as_slice))
            .collect()
    }
}

/// Recognition context shared by backfill and candidate calls.
pub(crate) struct ExpressionFrequencyRecognitionContext<'a> {
    pub(crate) context: &'a StoryContext,
    pub(crate) instructions: &'a str,
    pub(crate) request_id: &'a str,
    pub(crate) attempt_id: &'a str,
    pub(crate) cache_prefix: String,
    pub(crate) recent_history: String,
    pub(crate) window_turns: usize,
}

pub(crate) struct ExpressionFrequencyRecognition<'a> {
    pub(crate) storage: &'a Storage,
    pub(crate) client: &'a dyn StructuredClient,
}
/// Labels are valid only for the exact text that was recognized.
pub(crate) struct CandidateLabels {
    recognized: Option<(String, Vec<Label>)>,
}
impl CandidateLabels {
    pub(crate) fn new(narrative: &str, labels: Vec<Label>, enabled: bool) -> Self {
        Self {
            recognized: enabled.then(|| (narrative.into(), labels)),
        }
    }
    pub(crate) fn for_draft(
        self,
        draft: &crate::components::writing::TurnDraft,
    ) -> Option<Vec<Label>> {
        self.recognized
            .and_then(|(narrative, labels)| (narrative == draft.narrative).then_some(labels))
    }
}
pub(crate) struct ExpressionFrequencyRecognitionResult {
    pub(crate) diagnostics: crate::inference::types::ModelOutput<
        crate::components::expression_frequency::policy::Recognition,
    >,
    pub(crate) turns: BTreeMap<String, Vec<Label>>,
    pub(crate) candidate: Vec<Label>,
}
impl ExpressionFrequencyRecognition<'_> {
    pub(crate) async fn expression_frequency_history(
        &self,
        context: &StoryContext,
        config: &Config,
    ) -> Result<History> {
        let start = context
            .transcript
            .len()
            .saturating_sub(config.horizon_turns());
        let horizon = &context.transcript[start..];
        let turn_ids: Vec<String> = horizon.iter().map(|t| t.turn.id.clone()).collect();
        let cached = persistence::expression_frequency_labels(
            self.storage,
            config.recognition_fingerprint(),
            &turn_ids,
        )
        .await?;
        let mut missing = Request::default();
        let mut missing_turns = Vec::new();
        for turn in horizon.iter().filter(|t| !cached.contains_key(&t.turn.id)) {
            missing_turns.push(turn.turn.id.clone());
            for speech in config
                .catalog()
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
        r: &ExpressionFrequencyRecognitionContext<'_>,
        config: &Config,
        shared: &str,
        request: &Request,
    ) -> Result<ExpressionFrequencyRecognitionResult> {
        let output = client::recognize_expression_frequency(
            self.client,
            &crate::components::prompt::render_player_character(
                r.instructions,
                &r.context.session.player_character,
            ),
            &config.catalog().recognition_question(),
            &r.logical_context(shared, request)?,
        )
        .await?;
        let (turns, candidate) = request.labels(&output.value, config.catalog())?;
        Ok(ExpressionFrequencyRecognitionResult {
            diagnostics: output,
            turns,
            candidate,
        })
    }
}

impl<'a> ExpressionFrequencyRecognitionContext<'a> {
    fn logical_context(&self, shared: &str, request: &Request) -> Result<LogicalContext> {
        Ok(LogicalContext {
            input_binding: crate::inference::InputBinding::Whole,
            authority: Some(logical_authority(
                self.context,
                self.attempt_id,
                self.request_id,
                LANE,
                HistorySelection::Recent {
                    turns: self.window_turns,
                },
            )),
            kind: ContextKind::Snapshot,
            fixed: vec![ModelContent::user_text(&self.cache_prefix)],
            history: vec![ModelContent::user_text(&self.recent_history)],
            input: CallInput::Parts(vec![
                InputPart::cached(shared),
                InputPart::text(request.input()?),
            ]),
        })
    }
    pub(crate) fn new(
        scope: &TurnContext<'a>,
        config: &'a config::ExpressionFrequencyConfig,
    ) -> Self {
        Self {
            context: scope.context,
            instructions: &config.instructions,
            request_id: scope.request_id,
            attempt_id: scope.attempt_id,
            cache_prefix: context_cache_prefix(scope.context),
            recent_history: recent_transcript_input(scope.context, config.history_window),
            window_turns: config.history_window,
        }
    }
}
/// Speech and recognition request owned by the `expression_frequency` capability.
pub(crate) struct Candidate {
    pub(crate) recognition: Request,
}
pub(crate) struct Decision {
    pub(crate) suppressions: Vec<crate::components::expression_frequency::policy::Suppression>,
    pub(crate) requires_revision: bool,
    pub(crate) repair: Option<String>,
}
impl Candidate {
    pub(crate) fn prepare(
        config: &config::ExpressionFrequencyConfig,
        scope: &TurnContext<'_>,
        draft: &crate::components::writing::TurnDraft,
    ) -> Self {
        let speech = config
            .policy
            .as_ref()
            .map(|policy| {
                policy
                    .catalog()
                    .speeches(&draft.narrative, &scope.context.session.player_character)
            })
            .unwrap_or_default();
        let recognition = Request {
            items: speech.into_iter().map(|s| (None, s)).collect(),
        };
        Self { recognition }
    }
    pub(crate) fn shared_input(
        scope: &TurnContext<'_>,
        draft: &crate::components::writing::TurnDraft,
        world_input: &str,
    ) -> String {
        let draft = serde_json::to_string_pretty(&serde_json::json!({
            "narrative": draft.narrative,
            "options": draft.options,
        }))
        .expect("turn draft is serializable");
        format!(
            "\n\n## 当前时间\n\n{}\n\n## 本轮用户输入\n\n{}\n\n## Writer 候选\n\n<draft>\n{draft}\n</draft>{world_input}",
            scope.context.current_time, scope.input,
        )
    }
    pub(crate) fn decide(
        &self,
        config: &Config,
        history: &History,
        labels: &[Label],
        boundary: &str,
    ) -> Decision {
        let suppressions = config.suppress(
            &history.labels(),
            labels,
            self.recognition.items.iter().map(|(_, speech)| speech),
            boundary,
        );
        let requires_revision = suppressions.iter().any(|d| d.requires_revision);
        let repair = config.repair(&suppressions);
        Decision {
            suppressions,
            requires_revision,
            repair,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::writing::TurnDraft;
    fn context() -> StoryContext {
        serde_json::from_value(serde_json::json!({
            "session":{"id":"session","player_character":"嘉祥","scene_id":null,"fork_origin":null,"last_turn_id":"turn2","context_revision":2},
            "current_time":"","scene_context":"",
            "transcript":[
                {"turn":{"id":"turn1","session_id":"session","parent_turn_id":null,"request_id":"old1","turn_sequence":1,"user_input":"before","end_time":""},"narrative":"old speech"},
                {"turn":{"id":"turn2","session_id":"session","parent_turn_id":"turn1","request_id":"old2","turn_sequence":2,"user_input":"recent","end_time":""},"narrative":"latest speech"}
            ]
        })).unwrap()
    }
    #[test]
    fn recognition_history_and_authority_use_the_expression_frequency_window() {
        let context = context();
        let scope = TurnContext::new(&context, "current", "request", "attempt");
        let mut config = config::ExpressionFrequencyConfig {
            writer_model: "test-writer".into(),
            instructions: "expression_frequency".into(),
            history_window: 1,
            policy: None,
        };
        let recent = ExpressionFrequencyRecognitionContext::new(&scope, &config)
            .logical_context("candidate", &Request::default())
            .unwrap();
        assert_eq!(recent.authority.unwrap().committed_turn_ids, vec!["turn2"]);
        let rendered = serde_json::to_string(&recent.history).unwrap();
        assert!(rendered.contains("latest speech"));
        assert!(!rendered.contains("old speech"));
        config.history_window = 2;
        let full = ExpressionFrequencyRecognitionContext::new(&scope, &config)
            .logical_context("candidate", &Request::default())
            .unwrap();
        assert_eq!(
            full.authority.unwrap().committed_turn_ids,
            vec!["turn1", "turn2"]
        );
        let rendered = serde_json::to_string(&full.history).unwrap();
        assert!(rendered.contains("old speech"));
        assert!(rendered.contains("latest speech"));
    }
    #[test]
    fn candidate_rendering_preserves_visible_draft_and_explicit_world() {
        let mut context = context();
        context.current_time = "noon".into();
        let turn = TurnContext::new(&context, "current input", "request", "attempt");
        let config = config::ExpressionFrequencyConfig {
            writer_model: "test-writer".into(),
            instructions: "expression_frequency".into(),
            history_window: 1,
            policy: None,
        };
        let draft = TurnDraft {
            elapsed_minutes: 97,
            narrative: "香草：你好。".into(),
            options: vec![],
        };
        let candidate = Candidate::prepare(&config, &turn, &draft);
        let shared_input = Candidate::shared_input(&turn, &draft, "\nworld authority");
        assert_eq!(
            shared_input,
            "\n\n## 当前时间\n\nnoon\n\n## 本轮用户输入\n\ncurrent input\n\n## Writer 候选\n\n<draft>\n{\n  \"narrative\": \"香草：你好。\",\n  \"options\": []\n}\n</draft>\nworld authority"
        );
        assert!(!shared_input.contains("elapsed_minutes"));
        assert!(!shared_input.contains("old speech"));
        assert!(candidate.recognition.is_empty());
    }
    #[test]
    fn candidate_labels_follow_exact_narrative_including_empty_recognition() {
        let draft = TurnDraft {
            elapsed_minutes: 0,
            narrative: "香草：你好。".into(),
            options: vec![],
        };
        assert_eq!(
            CandidateLabels::new(&draft.narrative, vec![], true).for_draft(&draft),
            Some(vec![])
        );
        let mut revised = draft.clone();
        revised.narrative.push('！');
        assert_eq!(
            CandidateLabels::new(&draft.narrative, vec![], true).for_draft(&revised),
            None
        );
        let disabled = CandidateLabels::new(&draft.narrative, vec![], false);
        assert!(disabled.recognized.is_none());
        assert_eq!(disabled.for_draft(&draft), None);
    }
    #[test]
    fn history_completion_records_silent_turns_and_preserves_committed_order() {
        let first = Label {
            index: 0,
            speaker: "香草".into(),
            categories: vec![],
            relations: vec![],
        };
        let mut history = History {
            turn_ids: vec!["old".into(), "silent".into(), "recent".into()],
            cached: BTreeMap::from([("old".into(), vec![first.clone()])]),
            missing: Request::default(),
            missing_turns: vec!["silent".into(), "recent".into()],
        };
        let completed =
            history.completed_labels(BTreeMap::from([("recent".into(), vec![first.clone()])]));
        assert_eq!(completed.get("silent"), Some(&vec![]));
        history.cached.extend(completed);
        assert_eq!(
            history.labels(),
            vec![vec![first.clone()], vec![], vec![first]]
        );
    }
}
