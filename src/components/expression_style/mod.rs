//! ExpressionStyle recognition, input selection, and frequency decisions.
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
                    .history
                    .iter()
                    .any(|s| s.turn == t.turn.turn_sequence)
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
        let preservation_note=(decision.disallowed && !decision.requires_revision).then(||"本轮 runtime 声线抽签已禁止香草技术腔。候选原本没有此风格；修复其他问题时也不得新引入该风格，不重新抽签。\n".into());
        Ok(Decision {
            decision,
            preservation_note,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::expression_style::policy::Detection;
    use crate::components::expression_style::policy::HistoricalDetection;
    use crate::components::expression_style::policy::Speech;
    #[test]
    fn disallowed_absent_style_is_preserved_during_other_repairs() {
        let prompt = config::ExpressionStyleRecognitionConfig {
            instructions: "expression_style".into(),
            question: "question".into(),
        };
        let policy = crate::components::expression_style::policy::Config {
            speech_window: 1,
            rejection_step: 1.0,
        };
        let check = ExpressionStyleCheck {
            window: Window {
                history: vec![Speech {
                    turn: 1,
                    utterance: 1,
                    text: "機能".into(),
                }],
                candidate: "你好".into(),
            },
            config: &prompt,
            policy: &policy,
        };
        let history = vec![HistoricalDetection {
            turn: 1,
            utterance: 1,
            detection: Detection::Present {
                evidence: "機能".into(),
            },
        }];
        let absent = check
            .decide(
                Assessment {
                    history: history.clone(),
                    candidate: Detection::Absent,
                },
                "boundary",
            )
            .unwrap();
        assert!(absent.decision.disallowed);
        assert!(!absent.decision.requires_revision);
        assert!(
            absent
                .preservation_note
                .unwrap()
                .contains("修复其他问题时也不得新引入该风格，不重新抽签")
        );
        let present = check
            .decide(
                Assessment {
                    history,
                    candidate: Detection::Present {
                        evidence: "你好".into(),
                    },
                },
                "boundary",
            )
            .unwrap();
        assert!(present.decision.requires_revision);
        assert!(present.preservation_note.is_none());
        assert!(present.decision.repair().contains("不重新抽签"));
    }
}
