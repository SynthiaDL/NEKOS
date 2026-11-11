//! Schedule configured expression tasks and independent audits, then publish decisions.
use super::{
    Assessment, AttemptTrace, Drafted, ModelMetrics, NarrativeTurn, Result, ReviewFeedback,
    TurnNarrativePipeline,
};
use crate::components::{
    expression_tasks::{
        self, CandidateCache, Prepared,
        policy::{Decision, Recognition},
    },
    review::auditing::ReviewReport,
};
use crate::inference::types::{ModelOutput, StructuredClient};
use futures::{StreamExt, stream::FuturesUnordered};
pub(super) struct Audited {
    pub(super) report: ReviewReport,
    pub(super) candidate_labels: Vec<CandidateCache>,
}
struct TaskRun {
    decision: Decision,
    cache: Option<CandidateCache>,
    outputs: Vec<(String, ModelOutput<Recognition>)>,
}
impl<W: StructuredClient, C: StructuredClient> TurnNarrativePipeline<'_, W, C> {
    async fn expression_task(
        &self,
        task: &expression_tasks::config::TaskConfig,
        scope: &NarrativeTurn<'_>,
        feedback: &ReviewFeedback,
        draft: &Drafted,
    ) -> Result<TaskRun> {
        let client = self.expression_clients[&task.id].as_ref();
        let mut prepared = Prepared::new(
            task,
            client,
            self.storage,
            &scope.turn(),
            &draft.output.value.narrative,
            &feedback.review_world_input,
        )
        .await?;
        let requests = prepared.take_requests();
        let outputs = futures::future::join_all(requests.into_iter().map(|request| async move {
            let output = if request.is_empty() {
                None
            } else {
                Some(
                    expression_tasks::client::recognize(
                        client,
                        &request.instructions,
                        &request.question,
                        request.context.clone(),
                    )
                    .await?,
                )
            };
            Ok::<_, crate::Error>((request, output))
        }))
        .await;
        let mut diagnostics = vec![];
        for result in outputs {
            let (request, output) = result?;
            let stage = request.turn_id.as_ref().map_or_else(
                || format!("expression_task:{}:recognition", task.id),
                |id| format!("expression_task:{}:history:{id}", task.id),
            );
            prepared
                .accept(
                    self.storage,
                    request,
                    output
                        .as_ref()
                        .map_or(Recognition { rules: vec![] }, |o| o.value.clone()),
                )
                .await?;
            if let Some(output) = output {
                diagnostics.push((stage, output));
            }
        }
        let (decision, cache) = prepared.finish(
            task,
            &scope.sampling_key,
            &scope.context.session.player_character,
        );
        Ok(TaskRun {
            decision,
            cache,
            outputs: diagnostics,
        })
    }
    pub(super) async fn audit_draft(
        &self,
        scope: &NarrativeTurn<'_>,
        feedback: &mut ReviewFeedback,
        draft: &Drafted,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Audited> {
        let repetition_check = crate::components::review::repetition::RepetitionCheck::prepare(
            &self.review.repetition,
            &scope.turn(),
            feedback,
            &draft.output.value,
        )?;
        let feedback_ref = &*feedback;
        let expressions = futures::future::join_all(
            self.review
                .expression_tasks
                .iter()
                .filter(|t| t.enabled)
                .map(|task| async move {
                    (
                        task,
                        self.expression_task(task, scope, feedback_ref, draft).await,
                    )
                }),
        );
        let repetition = async {
            match &repetition_check {
                Some(check) => check
                    .assess(self.repetition_client.expect("enabled repetition bound"))
                    .await
                    .map(Some),
                None => Ok(None),
            }
        };
        let (audits, expressions, repetition) = futures::join!(
            self.run_audits(scope, feedback, draft, trace),
            expressions,
            repetition
        );
        let mut candidate_labels = vec![];
        let mut decisions = vec![];
        for (task, result) in expressions {
            let run = result?;
            let client = self.expression_clients[&task.id].as_ref();
            for (stage, output) in run.outputs {
                trace
                    .record_model_stage(&stage, client.backend_name(), client.model_name(), &output)
                    .await?;
            }
            if let Some(cache) = run.cache {
                candidate_labels.push(cache);
            }
            trace
                .record_stage(
                    &format!("expression_task:{}:decision", task.id),
                    "local",
                    "turn_frequency_rng",
                    serde_json::to_string(&run.decision)?,
                    ModelMetrics::default(),
                )
                .await?;
            decisions.push(run.decision);
        }
        if let Ok(Some(output)) = &repetition {
            let client = self.repetition_client.expect("assessed repetition");
            trace
                .record_model_stage(
                    "repetition",
                    client.backend_name(),
                    client.model_name(),
                    output,
                )
                .await?;
        }
        let decisions = crate::components::review::auditing::ReviewAdjudicator::decide(
            decisions,
            repetition?.map(|o| o.value),
        );
        let report = ReviewReport::conclude(audits?, self.review, decisions, feedback)?;
        Ok(Audited {
            report,
            candidate_labels,
        })
    }
    async fn run_audits(
        &self,
        scope: &NarrativeTurn<'_>,
        feedback: &ReviewFeedback,
        draft: &Drafted,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Vec<Assessment>> {
        let requests = self.review
            .audits
            .iter()
            .enumerate()
            .map(|(index, prompt)| {
                let client = &self.audit_clients[&prompt.id];
                let auditing = Self::auditing(client,prompt);
                async move {
                    tracing::info!(attempt_id = scope.attempt_id, audit = %prompt.id, "corrector audit started");
                    (
                        index,
                        prompt,
                        auditing
                            .audit(&scope.turn(), feedback, &draft.output.value)
                            .await,
                    )
                }
            });
        let mut pending: FuturesUnordered<_> = requests.collect();
        let mut outputs = Vec::new();
        let mut first_error = None;
        while let Some((index, prompt, result)) = pending.next().await {
            let result = match result {
                Ok(output) => {
                    tracing::info!(attempt_id = scope.attempt_id, audit = %prompt.id, duration_ms = output.metrics.duration_ms, requires_revision = output.value.value().requires_revision, "corrector audit completed");
                    trace
                        .record_model_stage(
                            &format!("audit_{}", prompt.id),
                            self.audit_clients[&prompt.id].backend_name(),
                            self.audit_clients[&prompt.id].model_name(),
                            &output,
                        )
                        .await?;
                    Ok(Assessment::from_output(prompt, output.value))
                }
                Err(error) => {
                    tracing::error!(attempt_id = scope.attempt_id, audit = %prompt.id, error = %format_args!("{error:#}"), "corrector audit failed");
                    trace
                        .record_stage(
                            &format!("audit_{}_error", prompt.id),
                            self.audit_clients[&prompt.id].backend_name(),
                            self.audit_clients[&prompt.id].model_name(),
                            format!("{error:#}"),
                            ModelMetrics::default(),
                        )
                        .await?;
                    Err(error)
                }
            };
            match result {
                Ok(assessment) => outputs.push((index, assessment)),
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        outputs.sort_by_key(|(index, _)| *index);
        Ok(outputs
            .into_iter()
            .map(|(_, assessment)| assessment)
            .collect())
    }
}
