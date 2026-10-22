//! Schedule draft generation alongside committed-label backfill.
use super::{
    AttemptTrace, ModelMetrics, NarrativeTurn, Result, ReviewFeedback, TurnNarrativePipeline,
    WriterOutput, log_writer_completion,
};
use crate::components::balance::History;
use crate::components::balance::persistence as balance_storage;
use crate::components::writing::TurnDraft;
use crate::components::writing::WritingSession;
use crate::inference::types::ModelContent;
use crate::inference::types::StructuredClient;
pub(super) struct Drafted {
    pub(super) output: WriterOutput<TurnDraft>,
    pub(super) response: ModelContent,
    pub(super) session: WritingSession,
    pub(super) balance_history: Option<History>,
}
impl<W: StructuredClient, C: StructuredClient> TurnNarrativePipeline<'_, W, C> {
    pub(super) async fn generate_draft(
        &self,
        scope: &NarrativeTurn<'_>,
        feedback: &ReviewFeedback,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Drafted> {
        let writing = self.writing();
        let balance_component = self.balance();
        let balance_component = balance_component.as_ref();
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
        let balance = self.review.balance.policy.as_ref();
        let mut balance_history = match balance {
            Some(config) => Some(
                balance_component
                    .expect("enabled Balance was bound at assembly")
                    .balance_history(scope.context, config)
                    .await?,
            ),
            None => None,
        };
        let backfill = async {
            match (balance, &balance_history) {
                (Some(config), Some(history)) if !history.missing.is_empty() => {
                    let recognizer = crate::components::balance::BalanceRecognitionContext::new(
                        &turn,
                        &self.review.balance,
                    );
                    balance_component
                        .expect("Balance client checked with history")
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
                    "balance_recognition_history",
                    self.balance_client
                        .expect("recognized Balance")
                        .backend_name(),
                    self.balance_client
                        .expect("recognized Balance")
                        .model_name(),
                    &recognized.diagnostics,
                )
                .await?;
        }
        let written = writing.accept_draft(&turn, &mut session, output?)?;
        if let (Some(config), Some(history), Some(recognized)) =
            (balance, balance_history.as_mut(), backfill?)
        {
            let labels = history.completed_labels(recognized.turns);
            balance_storage::save_balance_labels(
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
            balance_history,
        })
    }
}
