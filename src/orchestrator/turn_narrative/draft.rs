//! Schedule draft generation alongside committed-label backfill.
use super::{
    AttemptTrace, ModelMetrics, NarrativeTurn, Result, ReviewFeedback, TurnNarrativePipeline,
    WriterOutput, log_writer_completion,
};
use crate::components::expression_frequency::History;
use crate::components::expression_frequency::persistence as expression_frequency_storage;
use crate::components::writing::TurnDraft;
use crate::components::writing::WritingSession;
use crate::inference::types::ModelContent;
use crate::inference::types::StructuredClient;
pub(super) struct Drafted {
    pub(super) output: WriterOutput<TurnDraft>,
    pub(super) response: ModelContent,
    pub(super) session: WritingSession,
    pub(super) expression_frequency_history: Option<History>,
}
impl<W: StructuredClient, C: StructuredClient> TurnNarrativePipeline<'_, W, C> {
    pub(super) async fn generate_draft(
        &self,
        scope: &NarrativeTurn<'_>,
        feedback: &ReviewFeedback,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Drafted> {
        let writing = self.writing();
        let expression_frequency_component = self.expression_frequency();
        let expression_frequency_component = expression_frequency_component.as_ref();
        let mut session = writing
            .prepare(&scope.writing(&feedback.writer_world_input))
            .await?;
        if let Some(draws) = &session.expression_draws {
            trace
                .record_stage(
                    "expression_draw",
                    "local",
                    "equal_weight_rng",
                    serde_json::to_string(draws)?,
                    ModelMetrics::default(),
                )
                .await?;
        }
        let turn = scope.turn();
        let expression_frequency = self.review.expression_frequency.policy.as_ref();
        let mut expression_frequency_history = match expression_frequency {
            Some(config) => Some(
                expression_frequency_component
                    .expect("enabled ExpressionFrequency was bound at assembly")
                    .expression_frequency_history(scope.context, config)
                    .await?,
            ),
            None => None,
        };
        let backfill = async {
            match (expression_frequency, &expression_frequency_history) {
                (Some(config), Some(history)) if !history.missing.is_empty() => {
                    let recognizer = crate::components::expression_frequency::ExpressionFrequencyRecognitionContext::new(
                        &turn,
                        &self.review.expression_frequency,
                    );
                    expression_frequency_component
                        .expect("ExpressionFrequency client checked with history")
                        .recognize(&recognizer, config, "", &history.missing)
                        .await
                        .map(Some)
                }
                _ => Ok(None),
            }
        };
        let (output, backfill) = futures::join!(writing.draft(&turn, &session), backfill);
        if let Ok(output) = &output {
            trace
                .record_model_stage(
                    "writer_draft",
                    self.draft_client.backend_name(),
                    self.draft_client.model_name(),
                    output,
                )
                .await?;
        }
        if let Ok(Some(recognized)) = &backfill {
            trace
                .record_model_stage(
                    "expression_frequency_recognition_history",
                    self.expression_frequency_client
                        .expect("recognized ExpressionFrequency")
                        .backend_name(),
                    self.expression_frequency_client
                        .expect("recognized ExpressionFrequency")
                        .model_name(),
                    &recognized.diagnostics,
                )
                .await?;
        }
        let written = writing.accept_draft(&turn, &mut session, output?)?;
        if let (Some(config), Some(history), Some(recognized)) = (
            expression_frequency,
            expression_frequency_history.as_mut(),
            backfill?,
        ) {
            let labels = history.completed_labels(recognized.turns);
            expression_frequency_storage::save_expression_frequency_labels(
                self.storage,
                config.recognition_fingerprint(),
                &labels,
            )
            .await?;
            history.cached.extend(labels);
        }
        log_writer_completion("draft", scope.attempt_id, None, &written.output);
        Ok(Drafted {
            output: written.output,
            response: written.response,
            session,
            expression_frequency_history,
        })
    }
}
