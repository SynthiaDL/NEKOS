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
    review::{
        auditing::{ReviewReport, decide_capabilities},
        repetition::RepetitionAssessment,
    },
};
use futures::{StreamExt, stream::FuturesUnordered};
use nekos_inference::types::{ModelOutput, StructuredClient};
pub(super) struct Audited {
    pub(super) report: ReviewReport,
    pub(super) candidate_labels: Vec<CandidateCache>,
}
struct TaskRun {
    failures: Vec<(String, crate::Error)>,
    result: Result<Option<TaskDecision>>,
    outputs: Vec<(String, ModelOutput<Recognition>)>,
}
struct TaskDecision {
    decision: Decision,
    cache: Option<CandidateCache>,
}
struct RecordedExpressions {
    candidate_labels: Vec<CandidateCache>,
    // Task errors are propagated only after the other audit diagnostics are recorded.
    decisions: Result<Vec<Decision>>,
}

impl<W: StructuredClient, R: StructuredClient> TurnNarrativePipeline<'_, W, R> {
    async fn expression_task(
        &self,
        task: &expression_tasks::config::TaskConfig<expression_tasks::config::TaskChecked>,
        scope: &NarrativeTurn<'_>,
        world_context: &ReviewWorldContext,
        draft: &Drafted,
    ) -> TaskRun {
        let mut diagnostics = vec![];
        let mut failures = vec![];
        let result = async {
            let client = &self.expression_clients[&task.id];
            let mut prepared = Prepared::new(
                task,
                client,
                self.storage,
                &scope.turn(),
                &draft.output.value.narrative,
                &world_context.expression_world_input,
            )
            .await?;
            let candidate_group = self.groups.get(
                &crate::components::review::requests::ReviewBaseClientRef::ExpressionTask(
                    task.id.clone(),
                ),
            );
            let requests = prepared.take_requests();
            let outputs =
                futures::future::join_all(requests.into_iter().map(|request| async move {
                    let output = if request.is_empty() {
                        Ok(None)
                    } else {
                        // Only RequestTarget::Candidate shares the current boundary; historical
                        // backfill requests must stay isolated on their own earlier boundary.
                        let group = matches!(request.target, RequestTarget::Candidate)
                            .then_some(candidate_group)
                            .flatten();
                        let exec_client = super::super::clients::PrefixClient(client, group);
                        expression_tasks::client::recognize(
                            &exec_client,
                            &request.instructions,
                            request.context.clone(),
                        )
                        .await
                        .map(Some)
                    };
                    (request, output)
                }))
                .await;
            for (request, output) in outputs {
                let stage = match &request.target {
                    RequestTarget::Candidate => format!("expression_task:{}:recognition", task.id),
                    RequestTarget::Historical { turn_id, .. } => {
                        format!("expression_task:{}:history:{turn_id}", task.id)
                    }
                };
                let output = match output {
                    Ok(out) => out,
                    Err(error) => {
                        failures.push((stage, error));
                        continue;
                    }
                };
                let recognition = output
                    .as_ref()
                    .map_or(Recognition { rules: vec![] }, |o| o.value.clone());
                // A completed call remains diagnostic evidence even if acceptance fails.
                if let Some(output) = output {
                    diagnostics.push((stage, output));
                }
                // Preserve acceptance/cache writes only up to the first failure, while
                // retaining every completed sibling call from the concurrent batch.
                if failures.is_empty()
                    && let Err(error) = prepared.accept(self.storage, request, recognition).await
                {
                    failures.push((format!("expression_task:{}:decision", task.id), error));
                }
            }
            if !failures.is_empty() {
                return Ok(None);
            }
            let (decision, cache) = prepared.finish(
                task,
                &scope.sampling_key,
                &scope.context.session.player_character,
            );
            Ok(Some(TaskDecision { decision, cache }))
        }
        .await;
        TaskRun {
            failures,
            result,
            outputs: diagnostics,
        }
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
                Some(check) => {
                    let client = super::super::clients::PrefixClient(
                        self.repetition_client.expect("enabled repetition bound"),
                        self.groups
                            .get(&crate::components::review::requests::ReviewBaseClientRef::Repetition),
                    );
                    check.assess(&client).await.map(Some)
                }
                None => Ok(None),
            }
        };
        let (audits, expressions, repetition) = futures::join!(
            self.run_audits(scope, world_context, draft, trace),
            expressions,
            repetition
        );
        let expressions = self.record_expression_results(expressions, trace).await?;
        let repetition = trace.capture("repetition", repetition).await;
        self.record_repetition_result(&repetition, trace).await?;

        // Preserve error precedence after diagnostics: audits, expressions, repetition.
        let audits = audits?;
        let repetition_finding_intro = crate::components::prompt::render_player_character(
            &self.review.repetition.finding_intro,
            &scope.context.session.player_character,
        );
        let repetition_guidance = crate::components::prompt::render_player_character(
            &self.review.repetition.revision_guidance,
            &scope.context.session.player_character,
        );
        let decisions = decide_capabilities(
            expressions.decisions?,
            repetition?.map(|o| o.value),
            &repetition_finding_intro,
            &repetition_guidance,
        );
        let report = ReviewReport::conclude(
            audits,
            self.review,
            &scope.context.session.player_character,
            decisions,
            world_context,
        )?;
        Ok(Audited {
            report,
            candidate_labels: expressions.candidate_labels,
        })
    }
    async fn record_expression_results(
        &self,
        expressions: Vec<(
            &expression_tasks::config::TaskConfig<expression_tasks::config::TaskChecked>,
            TaskRun,
        )>,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<RecordedExpressions> {
        let mut candidate_labels = vec![];
        let mut decisions = vec![];
        let mut first_expression_error = None;
        for (task, run) in expressions {
            let client = &self.expression_clients[&task.id];
            for (stage, output) in run.outputs {
                trace
                    .record_model_stage(&stage, client.backend_name(), client.model_name(), &output)
                    .await?;
            }
            let mut result = run.result;
            for (stage, error) in run.failures {
                let failure = trace.capture(&stage, Err(error)).await;
                if result.is_ok() {
                    result = failure;
                }
            }
            match result {
                Ok(None) => unreachable!("missing expression decision has a recorded failure"),
                Ok(Some(run)) => {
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
                    if first_expression_error.is_none() {
                        first_expression_error = Some(error);
                    }
                }
            }
        }
        Ok(RecordedExpressions {
            candidate_labels,
            decisions: match first_expression_error {
                Some(error) => Err(error),
                None => Ok(decisions),
            },
        })
    }

    async fn record_repetition_result(
        &self,
        repetition: &Result<Option<ModelOutput<RepetitionAssessment>>>,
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
                let client = super::super::clients::PrefixClient(
                    &self.audit_clients[&audit_config.id],
                    self.groups.get(
                        &crate::components::review::requests::ReviewBaseClientRef::Audit(
                            audit_config.id.clone(),
                        ),
                    ),
                );
                async move {
                    tracing::info!(
                        attempt_id = scope.attempt_id,
                        audit = %audit_config.id,
                        "review audit started"
                    );
                    let mut previous = Vec::new();
                    let result = crate::components::review::auditing::audit(
                        &client,
                        audit_config,
                        &scope.turn(),
                        world_context,
                        &draft.output.value,
                        &mut previous,
                    )
                    .await;
                    (index, audit_config, previous, result)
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
        while let Some((index, audit_config, previous, result)) = pending.next().await {
            completed_count += 1;
            (self.progress)(crate::orchestrator::TurnProgress::ReviewProgress {
                completed: completed_count,
                total,
            });
            let result = trace
                .review_result(
                    &format!("audit_{}", audit_config.id),
                    &self.audit_clients[&audit_config.id],
                    &previous,
                    result,
                )
                .await;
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
