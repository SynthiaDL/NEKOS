//! Schedule configured expression tasks and independent audits, then publish decisions.
use super::{
    Assessment, AttemptTrace, Drafted, ModelMetrics, NarrativeTurn, Result, ReviewWorldContext,
    TurnNarrativePipeline,
};
use crate::components::{
    expression_tasks::{
        self, CandidateCache, Prepared, RequestTarget,
        policy::{Decision, Recognition},
    },
    review::auditing::{CapabilityDecisions, ReviewReport},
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
impl<W: StructuredClient, R: StructuredClient> TurnNarrativePipeline<'_, W, R> {
    async fn expression_task(
        &self,
        task: &expression_tasks::config::TaskConfig,
        scope: &NarrativeTurn<'_>,
        world_context: &ReviewWorldContext,
        draft: &Drafted,
    ) -> Result<TaskRun> {
        let client = self.expression_clients[&task.id].as_ref();
        let mut prepared = Prepared::new(
            task,
            client,
            self.storage,
            &scope.turn(),
            &draft.output.value.narrative,
            &world_context.expression_world_input,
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
            let stage = match &request.target {
                RequestTarget::Candidate => format!("expression_task:{}:recognition", task.id),
                RequestTarget::Historical { turn_id, .. } => {
                    format!("expression_task:{}:history:{turn_id}", task.id)
                }
            };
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
    async fn record_expression_runs(
        &self,
        expressions: Vec<(&expression_tasks::config::TaskConfig, Result<TaskRun>)>,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<(Vec<CandidateCache>, Vec<Decision>, Option<crate::Error>)> {
        let mut candidate_labels = vec![];
        let mut decisions = vec![];
        let mut first_error = None;
        for (task, result) in expressions {
            let client = self.expression_clients[&task.id].as_ref();
            match result {
                Ok(run) => {
                    for (stage, output) in run.outputs {
                        trace
                            .record_model_stage(
                                &stage,
                                client.backend_name(),
                                client.model_name(),
                                &output,
                            )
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
                Err(error) => {
                    trace
                        .record_stage(
                            &format!("expression_task:{}:error", task.id),
                            client.backend_name(),
                            client.model_name(),
                            format!("{error:#}"),
                            ModelMetrics::default(),
                        )
                        .await?;
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        Ok((candidate_labels, decisions, first_error))
    }

    async fn record_repetition_result(
        &self,
        repetition: &Result<
            Option<ModelOutput<crate::components::review::repetition::RepetitionAssessment>>,
        >,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<()> {
        match repetition {
            Ok(Some(output)) => {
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
            Ok(None) => {}
            Err(error) => {
                let client = self.repetition_client.expect("enabled repetition bound");
                trace
                    .record_stage(
                        "repetition_error",
                        client.backend_name(),
                        client.model_name(),
                        format!("{error:#}"),
                        ModelMetrics::default(),
                    )
                    .await?;
            }
        }
        Ok(())
    }

    pub(super) async fn audit_draft(
        &self,
        scope: &NarrativeTurn<'_>,
        world_context: &mut ReviewWorldContext,
        draft: &Drafted,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Audited> {
        let repetition_check = crate::components::review::repetition::RepetitionCheck::prepare(
            &self.review.repetition,
            &scope.turn(),
            world_context,
            &draft.output.value,
        )?;
        let world_context_ref = &*world_context;
        let expressions = futures::future::join_all(
            self.review
                .expression_tasks
                .iter()
                .filter(|t| t.enabled)
                .map(|task| async move {
                    (
                        task,
                        self.expression_task(task, scope, world_context_ref, draft)
                            .await,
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
            self.run_audits(scope, world_context, draft, trace),
            expressions,
            repetition
        );
        let (candidate_labels, decisions, first_expression_error) =
            self.record_expression_runs(expressions, trace).await?;
        self.record_repetition_result(&repetition, trace).await?;
        let audits = audits?;
        if let Some(error) = first_expression_error {
            return Err(error);
        }
        let decisions = CapabilityDecisions::decide(decisions, repetition?.map(|o| o.value));
        let report = ReviewReport::conclude(
            audits,
            self.review,
            &scope.context.session.player_character,
            decisions,
            world_context,
        )?;
        Ok(Audited {
            report,
            candidate_labels,
        })
    }
    async fn run_audits(
        &self,
        scope: &NarrativeTurn<'_>,
        world_context: &ReviewWorldContext,
        draft: &Drafted,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Vec<Assessment>> {
        let requests = self
            .review
            .audits
            .iter()
            .enumerate()
            .map(|(index, audit_config)| {
                let client = &self.audit_clients[&audit_config.id];
                let auditing = Self::auditing(client, audit_config);
                async move {
                    tracing::info!(
                        attempt_id = scope.attempt_id,
                        audit = %audit_config.id,
                        "review audit started"
                    );
                    (
                        index,
                        audit_config,
                        auditing
                            .audit(&scope.turn(), world_context, &draft.output.value)
                            .await,
                    )
                }
            });
        let mut pending: FuturesUnordered<_> = requests.collect();
        let total = self.review.audits.len();
        (self.progress)(crate::orchestrator::TurnProgress::ReviewProgress {
            completed: 0,
            total,
        });
        let mut completed_count = 0;
        let mut outputs = Vec::new();
        let mut first_error = None;
        while let Some((index, audit_config, result)) = pending.next().await {
            completed_count += 1;
            (self.progress)(crate::orchestrator::TurnProgress::ReviewProgress {
                completed: completed_count,
                total,
            });
            let result = match result {
                Ok(output) => {
                    tracing::info!(
                        attempt_id = scope.attempt_id,
                        audit = %audit_config.id,
                        duration_ms = output.metrics.duration_ms,
                        requires_revision = output.value.value().requires_revision,
                        "review audit completed"
                    );
                    trace
                        .record_model_stage(
                            &format!("audit_{}", audit_config.id),
                            self.audit_clients[&audit_config.id].backend_name(),
                            self.audit_clients[&audit_config.id].model_name(),
                            &output,
                        )
                        .await?;
                    Assessment::from_output(audit_config, output.value)
                }
                Err(error) => {
                    tracing::error!(
                        attempt_id = scope.attempt_id,
                        audit = %audit_config.id,
                        error = %format_args!("{error:#}"),
                        "review audit failed"
                    );
                    trace
                        .record_stage(
                            &format!("audit_{}_error", audit_config.id),
                            self.audit_clients[&audit_config.id].backend_name(),
                            self.audit_clients[&audit_config.id].model_name(),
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
