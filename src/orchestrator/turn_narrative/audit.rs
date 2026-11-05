//! Schedule independent audits and candidate recognition, then collect diagnostics.
use super::{
    Assessment, AttemptTrace, Drafted, ModelMetrics, NarrativeTurn, Result, ReviewFeedback,
    TurnNarrativePipeline,
};
use crate::components::expression_frequency::CandidateLabels;
use crate::components::review::auditing::ReviewReport;
use crate::inference::types::StructuredClient;
use futures::{StreamExt, stream::FuturesUnordered};
pub(super) struct Audited {
    pub(super) report: ReviewReport,
    pub(super) candidate_labels: CandidateLabels,
}
impl<W: StructuredClient, C: StructuredClient> TurnNarrativePipeline<'_, W, C> {
    #[expect(
        clippy::too_many_lines,
        reason = "keep concurrent audit scheduling and result publication in one workflow"
    )]
    pub(super) async fn audit_draft(
        &self,
        scope: &NarrativeTurn<'_>,
        feedback: &mut ReviewFeedback,
        draft: &Drafted,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Audited> {
        let turn = scope.turn();
        let candidate = crate::components::expression_frequency::Candidate::prepare(
            &self.review.expression_frequency,
            &turn,
            &draft.output.value,
        );
        let expression_style_check =
            crate::components::expression_style::ExpressionStyleCheck::prepare(
                &self.review.expression_style,
                &turn,
                &draft.output.value,
            );
        let repetition_check = crate::components::review::repetition::RepetitionCheck::prepare(
            &self.review.repetition,
            &turn,
            feedback,
            &draft.output.value,
        )?;
        let expression_frequency = self.expression_frequency();
        let recognition = async {
            match &self.review.expression_frequency.policy {
                Some(config) if !candidate.recognition.is_empty() => {
                    let expression_frequency = expression_frequency
                        .as_ref()
                        .expect("enabled ExpressionFrequency was bound at assembly");
                    let recognizer = crate::components::expression_frequency::ExpressionFrequencyRecognitionContext::new(
                        &turn,
                        &self.review.expression_frequency,
                    );
                    let shared_input =
                        crate::components::expression_frequency::Candidate::shared_input(
                            &turn,
                            &draft.output.value,
                            &feedback.review_world_input,
                        );
                    expression_frequency
                        .recognize(&recognizer, config, &shared_input, &candidate.recognition)
                        .await
                        .map(Some)
                }
                _ => Ok(None),
            }
        };
        let expression_style = async {
            if let Some(check) = &expression_style_check {
                let client = self
                    .expression_style_client
                    .expect("enabled ExpressionStyle was bound at assembly");
                check.recognize(client, &turn).await.map(Some)
            } else {
                Ok(None)
            }
        };
        let repetition = async {
            if let Some(check) = &repetition_check {
                let client = self
                    .repetition_client
                    .expect("enabled repetition was bound at assembly");
                check.assess(client).await.map(Some)
            } else {
                Ok(None)
            }
        };
        let (audits, recognition, expression_style, repetition) = futures::join!(
            self.run_audits(scope, feedback, draft, trace),
            recognition,
            expression_style,
            repetition
        );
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
        if let Ok(Some(output)) = &expression_style {
            let client = self
                .expression_style_client
                .expect("recognized ExpressionStyle");
            trace
                .record_model_stage(
                    "expression_style_recognition",
                    client.backend_name(),
                    client.model_name(),
                    output,
                )
                .await?;
        }
        if let Ok(Some(recognized)) = &recognition {
            trace
                .record_model_stage(
                    "expression_frequency_recognition",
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
        let audits = audits?;
        let candidate_labels = recognition?.map_or_else(Vec::new, |r| r.candidate);
        let expression_style_decision = match (&expression_style_check, expression_style?) {
            (Some(check), Some(output)) => Some(check.decide(output.value, &scope.sampling_key)?),
            (Some(_), None) => {
                return Err(crate::components::error::Error::InvalidModelOutput(
                    "missing expression_style recognition result".into(),
                )
                .into());
            }
            (None, _) => None,
        };
        let expression_frequency_decision = match (
            &self.review.expression_frequency.policy,
            &draft.expression_frequency_history,
        ) {
            (Some(config), Some(history)) => {
                Some(candidate.decide(config, history, &candidate_labels, &scope.sampling_key))
            }
            _ => None,
        };
        let decisions = crate::components::review::auditing::ReviewAdjudicator::decide(
            expression_style_decision,
            expression_frequency_decision,
            repetition?.map(|output| output.value),
        );
        if let Some(expression_style) = &decisions.expression_style {
            trace
                .record_stage(
                    "expression_style_decision",
                    "local",
                    "recency_probability_rng",
                    serde_json::to_string(expression_style)?,
                    ModelMetrics::default(),
                )
                .await?;
        }
        if let Some(expression_frequency) = &decisions.expression_frequency {
            trace
                .record_stage(
                    "expression_frequency_decision",
                    "local",
                    "window_probability_rng",
                    serde_json::to_string(
                        &serde_json::json!({"labels": candidate_labels, "suppressions": expression_frequency}),
                    )?,
                    ModelMetrics::default(),
                )
                .await?;
        }
        let report = ReviewReport::conclude(audits, self.review, decisions, feedback)?;
        Ok(Audited {
            report,
            candidate_labels: CandidateLabels::new(
                &draft.output.value.narrative,
                candidate_labels,
                self.review.expression_frequency.policy.is_some(),
            ),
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
