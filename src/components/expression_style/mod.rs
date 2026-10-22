//! `ExpressionStyle` recognition, input selection, and frequency decisions.
pub mod client;
pub mod config;
pub mod policy;
use crate::Result;
use crate::components::context::TurnContext;
use crate::components::context::authority_for_turn_ids;
use crate::components::context::context_cache_prefix;
use crate::components::expression_style::policy::Assessment;
use crate::components::expression_style::policy::Window;
use crate::components::prompt::render_player_character;
use crate::components::writing::TurnDraft;
use crate::inference::ContextKind;
use crate::inference::InputBinding;
use crate::inference::LogicalContext;
use crate::inference::types::CallInput;
use crate::inference::types::ModelContent;
use crate::inference::types::ModelOutput;
use crate::inference::types::StructuredClient;
use config::ExpressionStyleConfig;
pub(crate) struct ExpressionStyleCheck<'a> {
    pub(crate) window: Window,
    config: &'a config::ExpressionStyleRecognitionConfig,
    policy: &'a crate::components::expression_style::policy::Config,
}
pub(crate) struct Decision {
    pub(crate) decision: crate::components::expression_style::policy::Decision,
    pub(crate) preservation_note: Option<String>,
}
impl<'a> ExpressionStyleCheck<'a> {
    pub(crate) fn prepare(
        config: &'a ExpressionStyleConfig,
        scope: &TurnContext<'_>,
        draft: &TurnDraft,
    ) -> Option<Self> {
        config.monitoring.as_ref().and_then(|policy| {
            Window::new(scope.context, &draft.narrative, policy).map(|window| Self {
                window,
                config: &config.recognition,
                policy,
            })
        })
    }
    pub(crate) async fn recognize(
        &self,
        client: &dyn StructuredClient,
        scope: &TurnContext<'_>,
    ) -> Result<ModelOutput<Assessment>> {
        let selected_turn_ids = scope
            .context
            .transcript
            .iter()
            .filter(|t| {
                self.window
                    .rules
                    .iter()
                    .any(|rule| rule.history.iter().any(|s| s.turn == t.turn.turn_sequence))
            })
            .map(|t| t.turn.id.clone())
            .collect();
        let context = LogicalContext {
            input_binding: InputBinding::Whole,
            authority: Some(authority_for_turn_ids(
                scope.context,
                scope.attempt_id,
                scope.request_id,
                "expression_style_recognition",
                selected_turn_ids,
            )),
            kind: ContextKind::Snapshot,
            fixed: vec![ModelContent::user_text(context_cache_prefix(scope.context))],
            history: vec![],
            input: CallInput::Text(self.window.input()?),
        };
        client::recognize_expression_style(
            client,
            &render_player_character(
                &self.config.instructions,
                &scope.context.session.player_character,
            ),
            &render_player_character(
                &self.config.question,
                &scope.context.session.player_character,
            ),
            &context,
        )
        .await
    }
    pub(crate) fn decide(&self, assessment: Assessment, boundary: &str) -> Result<Decision> {
        let decision = self.window.decide(assessment, self.policy, boundary)?;
        let preservation_note = decision.preservation_note();
        Ok(Decision {
            decision,
            preservation_note,
        })
    }
}
