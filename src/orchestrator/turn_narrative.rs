//! Writer drafts, concurrent specialist audits, revisions, verification and ADV orchestration.
use super::{GeneratedTurnArtifacts, LocalDiagnosticStage, PlannedWorld, trace::AttemptTrace};
use crate::Result;
use crate::components::context::{StoryContext, TurnContext};
use crate::components::error::Error as ComponentError;
use crate::components::review::auditing::{self, Assessment};
use crate::components::review::config::CheckedReviewConfig;
use crate::components::review::feedback::ReviewWorldContext;
use crate::components::review::protocol::{FeedbackChecked, ReviewResult};
use crate::components::review::requirements::{RevisionDecision, RevisionState};
use crate::components::review::types::CheckedVerificationResult;
use crate::components::writing::client::WriterOutput;
use crate::components::writing::config::CheckedWritingConfig;
use crate::components::writing::{
    CheckedTurnDraft, RevisionInput, Writing, WritingInput, WritingSession,
};
use nekos_inference::types::{ModelContent, StructuredClient};
use nekos_storage::Storage;

/// Workflow identity and deterministic boundary for this turn narrative attempt.
struct NarrativeTurn<'a> {
    context: &'a StoryContext,
    input: &'a str,
    request_id: &'a str,
    attempt_id: &'a str,
    sampling_key: String,
}
impl<'a> NarrativeTurn<'a> {
    fn new(
        context: &'a StoryContext,
        input: &'a str,
        request_id: &'a str,
        attempt_id: &'a str,
        root: &str,
    ) -> Self {
        Self {
            context,
            input,
            request_id,
            attempt_id,
            sampling_key: context.session.branch_sampling_key(root),
        }
    }
    fn turn(&self) -> TurnContext<'a> {
        TurnContext::new(self.context, self.input, self.request_id, self.attempt_id)
    }
    fn writing<'b>(
        &'b self,
        world_input: &'b str,
        timing: Option<crate::components::writing::inputs::TurnTiming<'b>>,
    ) -> WritingInput<'b> {
        WritingInput {
            turn: self.turn(),
            world_input,
            timing,
        }
    }
}

pub(super) struct TurnNarrativePipeline<'a, W, R> {
    pub(super) adv: super::adv::AdvPipeline<'a>,
    pub(super) groups: &'a super::prewarm::ReviewGroups,
    pub(super) history: &'a [nekos_inference::types::ModelContent],
    pub(super) storage: &'a Storage,
    pub(super) draft_client: &'a W,
    pub(super) revision_client: &'a W,
    pub(super) audit_clients: &'a std::collections::BTreeMap<crate::components::review::AuditId, R>,
    pub(super) verification_client: &'a R,
    pub(super) revision_continuity_client: &'a R,
    pub(super) expression_clients: &'a std::collections::BTreeMap<
        String,
        super::clients::BoundClient<'a, dyn StructuredClient>,
    >,
    pub(super) repetition_client: Option<&'a dyn StructuredClient>,
    pub(super) workflow: &'a super::config::CheckedWorkflowConfig,
    pub(super) writer: &'a CheckedWritingConfig,
    pub(super) revision_writer: &'a CheckedWritingConfig,
    pub(super) review: &'a CheckedReviewConfig,
    pub(super) progress: &'a (dyn Fn(super::TurnProgress) + Send + Sync),
}
mod audit;
use audit::Audited;

struct Drafted {
    output: WriterOutput<CheckedTurnDraft>,
    response: ModelContent,
    session: WritingSession,
}

struct RevisionCheckResults {
    verification: ReviewResult<CheckedVerificationResult, FeedbackChecked>,
    continuity: Assessment,
}

impl<W: StructuredClient, R: StructuredClient> TurnNarrativePipeline<'_, W, R> {
    pub(super) async fn generate(
        &self,
        context: &StoryContext,
        input: &str,
        request_id: &str,
        root_session_id: &str,
        plan: Option<PlannedWorld>,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<GeneratedTurnArtifacts> {
        let scope = NarrativeTurn::new(
            context,
            input,
            request_id,
            trace.attempt_id(),
            root_session_id,
        );
        let mut world_context = ReviewWorldContext::new(
            plan,
            context.next_turn_number(),
            self.writer.world_boundary.clone(),
            self.revision_writer.world_boundary.clone(),
            self.review.prompts.clone(),
        )?;
        let draft = self.generate_draft(&scope, &world_context, trace).await?;
        let audit = self
            .audit_draft(&scope, &mut world_context, &draft, trace)
            .await?;
        Box::pin(self.revise_and_verify(&scope, world_context, draft, audit, trace)).await
    }

    async fn generate_draft(
        &self,
        scope: &NarrativeTurn<'_>,
        world_context: &ReviewWorldContext,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Drafted> {
        let writing = Writing {
            client: self.draft_client,
            config: self.writer,
            history: self.history,
        };
        let mut session = writing.prepare(&scope.writing(
            &world_context.writer_world_input,
            world_context.writer_timing(),
        ))?;
        let turn = scope.turn();
        let written = {
            let trace = &mut *trace;
            writing
                .draft(&turn, &mut session, |raw| async move {
                    trace
                        .record_model_stage(
                            "writer_draft",
                            self.draft_client.backend_name(),
                            self.draft_client.model_name(),
                            &raw,
                        )
                        .await
                })
                .await
        };
        let written = trace.capture("writer_draft", written).await?;
        log_writer_completion("draft", scope.attempt_id, None, &written.output);
        Ok(Drafted {
            output: written.output,
            response: written.response,
            session,
        })
    }

    async fn revise_and_verify(
        &self,
        scope: &NarrativeTurn<'_>,
        mut world_context: ReviewWorldContext,
        mut draft: Drafted,
        mut audit: Audited,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<GeneratedTurnArtifacts> {
        let max_revision_rounds = self.workflow.max_revision_rounds;
        let (final_result, response, revised, committed_history_prefix, adv) = if let Some(
            requirements,
        ) =
            audit.report.repair.take()
        {
            let mut state = RevisionState::new(requirements);
            let mut accepted = None;
            let revision_writing = Writing {
                client: self.revision_client,
                config: self.revision_writer,
                history: self.history,
            };
            for round in 1..=max_revision_rounds {
                (self.progress)(crate::orchestrator::TurnProgress::Revision {
                    round,
                    max_rounds: max_revision_rounds,
                });
                let diagnostic_name = if round == 1 {
                    "writer_revision".into()
                } else {
                    format!("writer_revision_{round}")
                };
                let written = {
                    let trace = &mut *trace;
                    let revision_stage = diagnostic_name.as_str();
                    revision_writing
                        .revise(
                            &scope.writing(
                                &world_context.revision_world_input,
                                world_context.writer_timing(),
                            ),
                            &RevisionInput {
                                candidate: state.candidate(&draft.output.value),
                                repair: &state.repair(&self.review.prompts),
                            },
                            &mut draft.session,
                            |raw| async move {
                                trace
                                    .record_model_stage(
                                        revision_stage,
                                        self.revision_client.backend_name(),
                                        self.revision_client.model_name(),
                                        &raw,
                                    )
                                    .await
                            },
                        )
                        .await
                };
                let written = trace.capture(&diagnostic_name, written).await?;
                log_writer_completion("revision", scope.attempt_id, Some(round), &written.output);

                // ADV reads the candidate text only. The checks can adjust
                // elapsed time on acceptance, but cannot rewrite these pages.
                let mut adv = self.adv.start(&written.output.value)?;
                let decision = self
                    .check_revision(
                        scope,
                        &world_context,
                        round,
                        auditing::RevisionCheckInput {
                            original: &draft.output.value,
                            candidate: &written.output.value,
                            state: &state,
                        },
                        adv.as_mut(),
                        trace,
                    )
                    .await
                    .and_then(|checks| {
                        state.assess(
                            written.output.value,
                            checks.verification,
                            checks.continuity,
                            &mut world_context,
                        )
                    });
                match decision {
                    Ok(RevisionDecision::Accepted(value)) => {
                        accepted = Some((value, written.response, adv));
                        break;
                    }
                    Ok(RevisionDecision::Rejected {
                        source,
                        review,
                        candidate,
                    }) => {
                        if let Some(run) = adv.take() {
                            run.discard(round, trace).await?;
                        }
                        if round == max_revision_rounds {
                            return Err(ComponentError::InvalidModelOutput(format!(
                                "{source} failed after {max_revision_rounds} revision rounds: {review}"
                            ))
                            .into());
                        }
                        state.retry(candidate, review);
                    }
                    Err(error) => {
                        if let Some(run) = adv.take()
                            && let Err(trace_error) = run.abort(trace).await
                            && !has_storage_error(&error)
                        {
                            return Err(trace_error);
                        }
                        return Err(error);
                    }
                }
            }
            let (value, response, adv) =
                accepted.expect("a passing verification sets the accepted revision");
            (value, response, true, Vec::new(), adv)
        } else {
            let prefix = draft.session.unrevised_committed_prefix(scope.context);
            (
                audit.report.accept_unrevised(draft.output.value),
                draft.response,
                false,
                prefix,
                None,
            )
        };
        let (plan, proposal_rejections) = world_context.into_parts();
        if !proposal_rejections.is_empty() {
            trace
                .record_local_stage(
                    LocalDiagnosticStage::ProposalRejections,
                    "proposal_feedback",
                    serde_json::to_string(&proposal_rejections)?,
                )
                .await?;
        }
        let adv = match adv {
            Some(run) => Some(run),
            None if !revised => self.adv.start(&final_result)?,
            None => None,
        };
        let adv = match adv {
            Some(run) => Some(Box::pin(run.finish(trace)).await?),
            None => None,
        };
        let writer_model = draft.session.into_history_model();
        let expression_labels = audit
            .candidate_labels
            .into_iter()
            .filter(|c| c.matches(&final_result.narrative))
            .collect();
        Ok(GeneratedTurnArtifacts {
            adv,
            writer_model,
            draft: final_result,
            response,
            revised,
            committed_history_prefix,
            expression_labels,
            plan,
        })
    }

    async fn check_revision(
        &self,
        scope: &NarrativeTurn<'_>,
        world_context: &ReviewWorldContext,
        round: usize,
        check: auditing::RevisionCheckInput<'_>,
        adv: Option<&mut super::adv::AdvRun<'_>>,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<RevisionCheckResults> {
        use crate::components::review::requests::ReviewBaseClientRef;
        let turn = scope.turn();
        let mut verification_calls = Vec::new();
        let mut continuity_calls = Vec::new();
        let verifier = super::clients::PrefixClient(
            self.verification_client,
            self.groups.get(&ReviewBaseClientRef::Verification),
        );
        let continuity_client = super::clients::PrefixClient(
            self.revision_continuity_client,
            self.groups.get(&ReviewBaseClientRef::RevisionContinuity),
        );
        let checks = async {
            futures::join!(
                auditing::verify(
                    &verifier,
                    &self.review.verification,
                    &self.review.prompts,
                    &turn,
                    world_context,
                    &check,
                    &mut verification_calls,
                ),
                auditing::check_revision_continuity(
                    &continuity_client,
                    &self.review.revision_continuity,
                    &turn,
                    world_context,
                    check.candidate,
                    &mut continuity_calls,
                )
            )
        };
        let (verification, continuity) = match adv {
            Some(run) => {
                Box::pin(run.during(checks, round, self.workflow.max_revision_rounds, trace))
                    .await?
            }
            None => checks.await,
        };
        let verification_stage = if round == 1 {
            "verification".into()
        } else {
            format!("verification_{round}")
        };
        let verification = trace
            .review_result(
                &verification_stage,
                self.verification_client,
                &verification_calls,
                verification,
            )
            .await;
        let continuity = trace
            .review_result(
                &format!("revision_continuity_{round}"),
                self.revision_continuity_client,
                &continuity_calls,
                continuity,
            )
            .await;
        if let Ok(output) = &verification {
            trace
                .record_model_stage(
                    &verification_stage,
                    self.verification_client.backend_name(),
                    self.verification_client.model_name(),
                    output,
                )
                .await?;
        }
        if let Ok(output) = &continuity {
            trace
                .record_model_stage(
                    &format!("revision_continuity_{round}"),
                    self.revision_continuity_client.backend_name(),
                    self.revision_continuity_client.model_name(),
                    output,
                )
                .await?;
        }
        let verification = verification?;
        let continuity = Assessment::from_revision_continuity(continuity?.value);

        Ok(RevisionCheckResults {
            verification: verification.value,
            continuity,
        })
    }
}

fn has_storage_error(error: &crate::Error) -> bool {
    for cause in error.chain() {
        if cause.is::<nekos_storage::Error>() {
            return true;
        }
    }
    false
}

fn log_writer_completion(
    stage: &str,
    attempt_id: &str,
    revision_round: Option<usize>,
    output: &WriterOutput<CheckedTurnDraft>,
) {
    tracing::info!(
        attempt_id,
        stage,
        revision_round,
        duration_ms = output.metrics.duration_ms,
        request_attempts = output.metrics.request_attempts,
        retry_wait_ms = output.metrics.retry_wait_ms,
        input_tokens = output.usage.input_tokens,
        cached_input_tokens = output.usage.cached_input_tokens,
        cache_write_input_tokens = output.usage.cache_write_input_tokens,
        output_tokens = output.usage.output_tokens,
        visible_output_tokens = output.usage.visible_output_tokens,
        reasoning_tokens = output.usage.reasoning_tokens,
        "writer completed"
    );
}
