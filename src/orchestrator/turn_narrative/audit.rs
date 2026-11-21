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
    result: Result<TaskDecision>,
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
        let result = async {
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
            let outputs =
                futures::future::join_all(requests.into_iter().map(|request| async move {
                    let output = if request.is_empty() {
                        None
                    } else {
                        Some(
                            expression_tasks::client::recognize(
                                client,
                                &request.instructions,
                                request.context.clone(),
                            )
                            .await?,
                        )
                    };
                    Ok::<_, crate::Error>((request, output))
                }))
                .await;
            let mut first_error = None;
            for result in outputs {
                let (request, output) = match result {
                    Ok(output) => output,
                    Err(error) => {
                        first_error.get_or_insert(error);
                        continue;
                    }
                };
                let stage = match &request.target {
                    RequestTarget::Candidate => format!("expression_task:{}:recognition", task.id),
                    RequestTarget::Historical { turn_id, .. } => {
                        format!("expression_task:{}:history:{turn_id}", task.id)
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
                if first_error.is_none()
                    && let Err(error) = prepared.accept(self.storage, request, recognition).await
                {
                    first_error = Some(error);
                }
            }
            if let Some(error) = first_error {
                return Err(error);
            }
            let (decision, cache) = prepared.finish(
                task,
                &scope.sampling_key,
                &scope.context.session.player_character,
            );
            Ok(TaskDecision { decision, cache })
        }
        .await;
        TaskRun {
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
        let expressions = self.record_expression_results(expressions, trace).await?;
        self.record_repetition_result(&repetition, trace).await?;

        // Preserve error precedence after diagnostics: audits, expressions, repetition.
        let audits = audits?;
        let decisions = decide_capabilities(expressions.decisions?, repetition?.map(|o| o.value));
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
            let client = self.expression_clients[&task.id].as_ref();
            for (stage, output) in run.outputs {
                trace
                    .record_model_stage(&stage, client.backend_name(), client.model_name(), &output)
                    .await?;
            }
            match run.result {
                Ok(run) => {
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
                let client = &self.audit_clients[&audit_config.id];
                async move {
                    tracing::info!(
                        attempt_id = scope.attempt_id,
                        audit = %audit_config.id,
                        "review audit started"
                    );
                    (
                        index,
                        audit_config,
                        crate::components::review::auditing::audit(
                            client,
                            audit_config,
                            &scope.turn(),
                            world_context,
                            &draft.output.value,
                        )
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
