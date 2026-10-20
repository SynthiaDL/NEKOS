//! Schedule draft generation alongside committed-label backfill.
use super::{
    AttemptTrace, CorrectorClient, ModelMetrics, Result, ReviewFeedback, ReviewPipeline,
    ReviewTurn, WriterClient, WriterOutput, log_writer_completion,
};
use crate::{
    components::review::{balance::History, writing::WritingSession},
    domain::narrative::TurnDraft,
    inference::types::ModelContent,
};
pub(super) struct Drafted {
    pub(super) output: WriterOutput<TurnDraft>,
    pub(super) response: ModelContent,
    pub(super) session: WritingSession,
    pub(super) balance_history: Option<History>,
}
impl<W: WriterClient, C: CorrectorClient> ReviewPipeline<'_, W, C> {
    pub(super) async fn generate_draft(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &ReviewFeedback<'_>,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Drafted> {
        let writing = self.writing();
        let balance_component = self.balance();
        let mut session = writing.prepare(scope, feedback).await?;
        if let Some(draws) = &session.expression_draws {
            trace
                .record_stage(
                    "expression_draw",
                    "local",
                    "equal_weight_rng",
                    &serde_json::to_string(draws)?,
                    ModelMetrics::default(),
                )
                .await?;
        }
        let recognizer = scope.recognizer(self.prompts.corrector.sliding_window_turns);
        let balance = self.prompts.corrector.balance.as_ref();
        let mut balance_history = match balance {
            Some(config) => Some(
                balance_component
                    .balance_history(scope.context, config)
                    .await?,
            ),
            None => None,
        };
        let backfill = async {
            match (balance, &balance_history) {
                (Some(config), Some(history)) if !history.missing.is_empty() => balance_component
                    .recognize(&recognizer, config, "", &history.missing)
                    .await
                    .map(Some),
                _ => Ok(None),
            }
        };
        let (output, backfill) = futures::join!(writing.draft(scope, &session), backfill);
        if let Ok(output) = &output {
            trace
                .record_model_stage(
                    "writer_draft",
                    self.writer.backend_name(),
                    self.writer.model_name(),
                    output,
                )
                .await?;
        }
        if let Ok(Some(recognized)) = &backfill {
            trace
                .record_model_stage(
                    "balance_recognition_history",
                    self.corrector.backend_name(),
                    self.corrector.model_name(),
                    &recognized.diagnostics,
                )
                .await?;
        }
        let written = writing.accept_draft(scope, &mut session, output?)?;
        if let (Some(config), Some(history), Some(recognized)) =
            (balance, balance_history.as_mut(), backfill?)
        {
            let labels = history.complete(recognized.turns);
            crate::repository::Repository::new(self.storage)
                .save_balance_labels(&config.version, &labels)
                .await?;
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
