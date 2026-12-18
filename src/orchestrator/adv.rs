use super::{
    AttemptTrace, LocalDiagnosticStage, Orchestrator, SessionSnapshot, StructuredClient,
    TurnProgress, clients::BoundClient,
};
use crate::{
    Result,
    components::{
        adv::{CheckedTrack, Failure, Selection},
        context::TurnContext,
        writing::CheckedTurnDraft,
    },
};

impl<W: StructuredClient, R: StructuredClient, P: StructuredClient> Orchestrator<W, R, P> {
    pub(super) async fn select_backgrounds(
        &self,
        snapshot: &SessionSnapshot,
        input: &str,
        draft: &CheckedTurnDraft,
        lanes: &nekos_inference::SessionLanes,
        progress: &(dyn Fn(TurnProgress) + Send + Sync),
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Option<CheckedTrack>> {
        let Some(binding) = &self.clients.adv else {
            return Ok(None);
        };
        let turn = TurnContext::new(
            &snapshot.story,
            input,
            trace.request_id(),
            trace.attempt_id(),
        );
        let Some((selection, request)) = Selection::prepare(&snapshot.adv, &turn, draft, binding)?
        else {
            return Ok(None);
        };
        progress(TurnProgress::AdvSelection);
        let schema = request.schema.clone();
        let input = request.input.text().into_owned();
        let client = BoundClient::new(binding.client.as_ref(), lanes);
        let stage = "adv_selection";
        let backend = client.backend_name();
        let model = client.model_name();
        tracing::info!(backend, model, "selecting ADV backgrounds");
        let result = match client.complete_native(request).await {
            Ok(output) => {
                let mut raw = output.into_completion();
                raw.input = Some(input);
                trace
                    .record_model_stage(stage, backend, model, &raw)
                    .await?;
                let checked = selection.accept(raw.value, &schema);
                if let Err(error) = &checked {
                    trace
                        .record_validation_stage("adv_validation", format!("{error:#}"))
                        .await?;
                }
                checked
            }
            Err(error) => {
                let error = crate::Error::from(error);
                if super::find_context_limit_error(&error).is_some() {
                    if binding.failure() == Failure::Abort {
                        return Err(error);
                    }
                    trace.record_context_limit_error(stage, &error).await?;
                } else {
                    trace
                        .record_error_stage(
                            "adv_selection_error",
                            backend,
                            model,
                            Some(input),
                            format!("{error:#}"),
                        )
                        .await?;
                }
                Err(error)
            }
        };
        let decision = match result {
            Ok(accepted) => accepted,
            Err(error) if binding.failure() == Failure::Neutral => {
                tracing::warn!(%error,"ADV selection unavailable, using neutral background");
                CheckedTrack::unavailable()
            }
            Err(error) => return Err(error),
        };
        trace
            .record_local_stage(
                LocalDiagnosticStage::AdvDecision,
                "adv",
                serde_json::to_string(&serde_json::json!({
                    "summary":decision.summary(), "track":decision.details()
                }))?,
            )
            .await?;
        Ok(Some(decision))
    }
}
