//! Schedule independent audits and candidate recognition, then collect diagnostics.
use super::{
    Assessment, AttemptTrace, CorrectorClient, Drafted, ModelMetrics, Result, ReviewFeedback,
    ReviewPipeline, ReviewTurn, WriterClient,
};
use crate::components::review::{
    auditing::{CandidateReviewInputs, ReviewReport},
    balance::CandidateLabels,
};
use crate::config::Error as ConfigError;
use futures::{StreamExt, stream::FuturesUnordered};
pub(super) struct Audited {
    pub(super) report: ReviewReport,
    pub(super) candidate_labels: CandidateLabels,
}
impl<W: WriterClient, C: CorrectorClient> ReviewPipeline<'_, W, C> {
    #[expect(
        clippy::too_many_lines,
        reason = "keep concurrent audit scheduling and result publication in one workflow"
    )]
    pub(super) async fn audit_draft(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &mut ReviewFeedback<'_>,
        draft: &Drafted,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Audited> {
        let candidate = CandidateReviewInputs::new(
            &self.prompts.corrector,
            scope,
            &feedback.review_world_input,
            &draft.output.value,
        );
        let recognizer = scope.recognizer(
            self.prompts.corrector.balance.history_window,
            &self.prompts.corrector.balance.instructions,
        );
        let balance = self.balance();
        let recognition = async {
            match &self.prompts.corrector.balance.policy {
                Some(config) if !candidate.recognition.is_empty() => balance
                    .as_ref()
                    .ok_or_else(|| {
                        ConfigError::InvalidConfiguration("missing Balance client".into())
                    })?
                    .recognize(
                        &recognizer,
                        config,
                        &candidate.recent_shared,
                        &candidate.recognition,
                    )
                    .await
                    .map(Some),
                _ => Ok(None),
            }
        };
        let voice = async {
            if let Some(check) = &candidate.voice {
                let client = self.clients.voice.as_deref().ok_or_else(|| {
                    ConfigError::InvalidConfiguration("missing Voice client".into())
                })?;
                crate::components::review::voice::VoiceRecognition {
                    client,
                    prompt: &self.prompts.corrector.voice.recognition,
                }
                .recognize(scope, &check.window)
                .await
                .map(Some)
            } else {
                Ok(None)
            }
        };
        let (audits, recognition, voice) = futures::join!(
            self.run_audits(scope, feedback, draft, &candidate, trace),
            recognition,
            voice
        );
        if let Ok(Some(output)) = &voice {
            let client = self.clients.voice.as_ref().expect("recognized Voice");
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
                    self.clients
                        .balance
                        .as_ref()
                        .expect("recognized Balance")
                        .backend_name(),
                    self.clients
                        .balance
                        .as_ref()
                        .expect("recognized Balance")
                        .model_name(),
                    &recognized.diagnostics,
                )
                .await?;
        }
        let audits = audits?;
        let candidate_labels = recognition?.map_or_else(Vec::new, |r| r.candidate);
        let decisions = crate::components::review::auditing::ReviewAdjudicator {
            prompt: &self.prompts.corrector,
        }
        .decide(
            scope,
            &candidate,
            &audits,
            draft.balance_history.as_ref(),
            &candidate_labels,
            voice?.map(|o| o.value),
        )?;
        if let Some(voice) = &decisions.voice {
            trace
                .record_stage(
                    "voice_style_decision",
                    "local",
                    "recency_probability_rng",
                    &serde_json::to_string(voice)?,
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
                    &serde_json::to_string(
                        &serde_json::json!({"labels": candidate_labels, "suppressions": balance}),
                    )?,
                    ModelMetrics::default(),
                )
                .await?;
        }
        let report = ReviewReport::conclude(&audits, decisions, feedback)?;
        Ok(Audited {
            report,
            candidate_labels: CandidateLabels::new(
                &draft.output.value.narrative,
                candidate_labels,
                self.prompts.corrector.balance.policy.is_some(),
            ),
        })
    }
    async fn run_audits(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &ReviewFeedback<'_>,
        draft: &Drafted,
        candidate: &CandidateReviewInputs<'_>,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Vec<Assessment>> {
        let requests = self
            .prompts
            .corrector
            .audits
            .iter()
            .enumerate()
            .map(|(index, prompt)| {
                let client = &*self.clients.audits[&prompt.name];
                let auditing = self.auditing(client);
                async move {
                    tracing::info!(attempt_id = scope.attempt_id, audit = %prompt.name, "corrector audit started");
                    (
                        index,
                        prompt,
                        auditing
                            .audit(scope, feedback, &draft.output.value, prompt, candidate)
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
                    tracing::info!(attempt_id = scope.attempt_id, audit = %prompt.name, duration_ms = output.metrics.duration_ms, requires_revision = output.value.requires_revision, "corrector audit completed");
                    trace
                        .record_model_stage(
                            &format!("audit_{}", prompt.name),
                            self.clients.audits[&prompt.name].backend_name(),
                            self.clients.audits[&prompt.name].model_name(),
                            &output,
                        )
                        .await?;
                    Ok(Assessment::from_output(prompt, &output.value))
                }
                Err(error) => {
                    tracing::error!(attempt_id = scope.attempt_id, audit = %prompt.name, error = %format_args!("{error:#}"), "corrector audit failed");
                    trace
                        .record_stage(
                            &format!("audit_{}_error", prompt.name),
                            self.clients.audits[&prompt.name].backend_name(),
                            self.clients.audits[&prompt.name].model_name(),
                            &format!("{error:#}"),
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
