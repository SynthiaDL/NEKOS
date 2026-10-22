//! Schedule independent audits and candidate recognition, then collect diagnostics.
use super::{
    Assessment, AttemptTrace, Drafted, ModelMetrics, NarrativeTurn, Result, ReviewFeedback,
    TurnNarrativePipeline,
};
use crate::components::balance::CandidateLabels;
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
        let candidate = crate::components::balance::Candidate::prepare(
            &self.review.balance,
            &turn,
            &draft.output.value,
        );
        let voice_check = crate::components::voice::VoiceCheck::prepare(
            &self.review.voice,
            &turn,
            &draft.output.value,
        );
        let balance = self.balance();
        let recognition = async {
            match &self.review.balance.policy {
                Some(config) if !candidate.recognition.is_empty() => {
                    let balance = balance
                        .as_ref()
                        .expect("enabled Balance was bound at assembly");
                    let recognizer = crate::components::balance::BalanceRecognitionContext::new(
                        &turn,
                        &self.review.balance,
                    );
                    let shared_input = crate::components::balance::Candidate::shared_input(
                        &turn,
                        &draft.output.value,
                        &feedback.review_world_input,
                    );
                    balance
                        .recognize(&recognizer, config, &shared_input, &candidate.recognition)
                        .await
                        .map(Some)
                }
                _ => Ok(None),
            }
        };
        let voice = async {
            if let Some(check) = &voice_check {
                let client = self
                    .voice_client
                    .expect("enabled Voice was bound at assembly");
                check.recognize(client, &turn).await.map(Some)
            } else {
                Ok(None)
            }
        };
        let (audits, recognition, voice) = futures::join!(
            self.run_audits(scope, feedback, draft, trace),
            recognition,
            voice
        );
        if let Ok(Some(output)) = &voice {
            let client = self.voice_client.expect("recognized Voice");
            trace
                .record_model_stage(
                    "voice_recognition",
                    client.backend_name(),
                    client.model_name(),
                    output,
                )
                .await?;
        }
        if let Ok(Some(recognized)) = &recognition {
            trace
                .record_model_stage(
                    "balance_recognition",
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
        let audits = audits?;
        let candidate_labels = recognition?.map_or_else(Vec::new, |r| r.candidate);
        let voice_decision = match (&voice_check, voice?) {
            (Some(check), Some(output)) => Some(check.decide(output.value, &scope.sampling_key)?),
            (Some(_), None) => {
                return Err(crate::components::error::Error::InvalidModelOutput(
                    "missing voice recognition result".into(),
                )
                .into());
            }
            (None, _) => None,
        };
        let balance_decision = match (&self.review.balance.policy, &draft.balance_history) {
            (Some(config), Some(history)) => {
                Some(candidate.decide(config, history, &candidate_labels, &scope.sampling_key))
            }
            _ => None,
        };
        let decisions = crate::components::review::auditing::ReviewAdjudicator::decide(
            voice_decision,
            balance_decision,
        );
        if let Some(voice) = &decisions.voice {
            trace
                .record_stage(
                    "voice_style_decision",
                    "local",
                    "recency_probability_rng",
                    serde_json::to_string(voice)?,
                    ModelMetrics::default(),
                )
                .await?;
        }
        if let Some(balance) = &decisions.balance {
            trace
                .record_stage(
                    "balance_decision",
                    "local",
                    "window_probability_rng",
                    serde_json::to_string(
                        &serde_json::json!({"labels": candidate_labels, "suppressions": balance}),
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
                self.review.balance.policy.is_some(),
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
