//! Writer drafts, concurrent specialist audits, revisions and final verification.
use super::{PlannedWorld, trace::AttemptTrace};
use crate::Result;
use crate::components::context::{StoryContext, TurnContext};
use crate::components::error::Error as ComponentError;
use crate::components::review::auditing::{self, Assessment};
use crate::components::review::config::CheckedReviewConfig;
use crate::components::review::feedback::ReviewWorldContext;
use crate::components::review::protocol::{FeedbackChecked, ReviewResult};
use crate::components::review::requirements::{RevisionDecision, RevisionState};
use crate::components::review::types::VerificationResult;
use crate::components::writing::client::WriterOutput;
use crate::components::writing::config::CheckedWritingConfig;
use crate::components::writing::{
    CheckedTurnDraft, RevisionInput, Writing, WritingInput, WritingSession,
};
use nekos_inference::types::{ModelContent, ModelMetrics, StructuredClient};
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
    fn writing<'b>(&'b self, world_input: &'b str) -> WritingInput<'b> {
        WritingInput {
            turn: self.turn(),
            world_input,
        }
    }
}

pub(super) struct TurnNarrativePipeline<'a, W, R> {
    pub(super) writer_runtime: Option<&'a nekos_inference::Runtime>,
    pub(super) revision_runtime: Option<&'a nekos_inference::Runtime>,
    pub(super) groups: &'a super::prewarm::ReviewGroups,
    pub(super) history: &'a [nekos_inference::types::ModelContent],
    pub(super) storage: &'a Storage,
    pub(super) draft_client: &'a W,
    pub(super) revision_client: &'a W,
    pub(super) audit_clients: &'a std::collections::BTreeMap<crate::components::review::AuditId, R>,
    pub(super) verification_client: &'a R,
    pub(super) revision_continuity_client: &'a R,
    pub(super) expression_clients:
        &'a std::collections::BTreeMap<String, Box<dyn StructuredClient>>,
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
    verification: ReviewResult<VerificationResult, FeedbackChecked>,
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
    ) -> Result<TurnNarrative> {
        let scope = NarrativeTurn::new(
            context,
            input,
            request_id,
            trace.attempt_id(),
            root_session_id,
        );
        let mut world_context = ReviewWorldContext::new(plan, context.next_turn_number())?;
        let draft = self.generate_draft(&scope, &world_context, trace).await?;
        let audit = self
            .audit_draft(&scope, &mut world_context, &draft, trace)
            .await?;
        self.revise_and_verify(&scope, world_context, draft, audit, trace)
            .await
    }

    async fn generate_draft(
        &self,
        scope: &NarrativeTurn<'_>,
        world_context: &ReviewWorldContext,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Drafted> {
        let client = ScopedClient(
            self.draft_client,
            self.writer_runtime.map(Execution::History),
        );
        let writing = Writing {
            client: &client,
            config: self.writer,
            history: self.history,
        };
        let mut session = writing.prepare(&scope.writing(&world_context.writer_world_input));
        let turn = scope.turn();
        let output = trace
            .capture("writer_draft", writing.draft(&turn, &session).await)
            .await?;
        trace
            .record_model_stage(
                "writer_draft",
                self.draft_client.backend_name(),
                self.draft_client.model_name(),
                &output,
            )
            .await?;
        let written = writing.accept_draft(&turn, &mut session, output)?;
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
    ) -> Result<TurnNarrative> {
        let max_revision_rounds = self.workflow.max_revision_rounds;
        let (final_result, response, revised, committed_history_prefix) = if let Some(
            requirements,
        ) =
            audit.report.repair.take()
        {
            let mut state = RevisionState::new(requirements);
            let mut accepted = None;
            let revision_client = ScopedClient(self.revision_client, self.revision_runtime.map(Execution::History));
            let revision_writing = Writing {
                client: &revision_client,
                config: self.revision_writer,
                history: self.history,
            };
            for round in 1..=max_revision_rounds {
                (self.progress)(crate::orchestrator::TurnProgress::Revision {
                    round,
                    max_rounds: max_revision_rounds,
                });
                let written = revision_writing
                    .revise(
                        &scope.writing(&world_context.writer_world_input),
                        &RevisionInput {
                            candidate: state.candidate(&draft.output.value),
                            repair: &state.repair(),
                        },
                        &mut draft.session,
                    )
                    .await;
                let diagnostic_name = if round == 1 {
                    "writer_revision".into()
                } else {
                    format!("writer_revision_{round}")
                };
                let written = trace.capture(&diagnostic_name, written).await?;
                trace
                    .record_model_stage(
                        &diagnostic_name,
                        self.revision_client.backend_name(),
                        self.revision_client.model_name(),
                        &written.output,
                    )
                    .await?;
                log_writer_completion("revision", scope.attempt_id, Some(round), &written.output);

                let checks = self
                    .check_revision(
                        scope,
                        &world_context,
                        round,
                        auditing::RevisionCheckInput {
                            original: &draft.output.value,
                            candidate: &written.output.value,
                            state: &state,
                        },
                        trace,
                    )
                    .await?;

                match state.assess(
                    written.output.value,
                    checks.verification,
                    checks.continuity,
                    &mut world_context,
                )? {
                    RevisionDecision::Accepted(value) => {
                        accepted = Some((value, written.response));
                        break;
                    }
                    RevisionDecision::Rejected {
                        source,
                        review,
                        candidate,
                    } => {
                        if round == max_revision_rounds {
                            return Err(ComponentError::InvalidModelOutput(format!(
                                    "{source} failed after {max_revision_rounds} revision rounds: {review}"
                                ))
                                .into());
                        }
                        state.retry(candidate, review);
                    }
                }
            }
            let (value, response) =
                accepted.expect("a passing verification sets the accepted revision");
            (value, response, true, Vec::new())
        } else {
            let pre_turn_len = draft.session.history.len().saturating_sub(2);
            let mut prefix = Vec::with_capacity(pre_turn_len + 1);
            prefix.push(ModelContent::user_text(
                crate::components::context::context_cache_prefix(scope.context),
            ));
            prefix.extend_from_slice(&draft.session.history[..pre_turn_len]);
            (
                audit.report.accept_unrevised(draft.output.value),
                draft.response,
                false,
                prefix,
            )
        };
        let writer_model = draft.session.history_model;
        let expression_labels = audit
            .candidate_labels
            .into_iter()
            .filter(|c| c.matches(&final_result.narrative))
            .collect();
        let (plan, proposal_rejections) = world_context.into_parts();
        Ok(TurnNarrative {
            writer_model,
            draft: final_result,
            response,
            revised,
            committed_history_prefix,
            expression_labels,
            proposal_rejections,
            plan,
        })
    }

    async fn check_revision(
        &self,
        scope: &NarrativeTurn<'_>,
        world_context: &ReviewWorldContext,
        round: usize,
        check: auditing::RevisionCheckInput<'_>,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<RevisionCheckResults> {
        let turn = scope.turn();
        let mut verification_calls = Vec::new();
        let mut continuity_calls = Vec::new();
        use crate::components::review::requests::ReviewBaseClientRef;
        let verifier = ScopedClient(
            self.verification_client,
            self.groups
                .get(&ReviewBaseClientRef::Verification)
                .map(Execution::Fork),
        );
        let continuity_client = ScopedClient(
            self.revision_continuity_client,
            self.groups
                .get(&ReviewBaseClientRef::RevisionContinuity)
                .map(Execution::Fork),
        );
        let (verification, continuity) = futures::join!(
            auditing::verify(
                &verifier,
                &self.review.verification,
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
        );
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
        let continuity = Assessment::from_revision_continuity(continuity?.value)?;

        Ok(RevisionCheckResults {
            verification: verification.value,
            continuity,
        })
    }
}

/// Generated turn narrative and associated state, ready for the outer workflow to commit.
pub(super) struct TurnNarrative {
    pub(super) plan: Option<PlannedWorld>,
    pub(super) writer_model: String,
    pub(super) proposal_rejections: Vec<crate::components::planning::RejectionRecord>,
    pub(super) draft: CheckedTurnDraft,
    pub(super) response: ModelContent,
    pub(super) revised: bool,
    pub(super) committed_history_prefix: Vec<ModelContent>,
    pub(super) expression_labels: Vec<crate::components::expression_tasks::CandidateCache>,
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

enum Execution<'a> {
    History(&'a nekos_inference::Runtime),
    Fork(&'a nekos_inference::ForkGroup),
}
struct ScopedClient<'a, C>(&'a C, Option<Execution<'a>>);

impl<C: StructuredClient> StructuredClient for ScopedClient<'_, C> {
    fn effective_options(
        &self,
        options: nekos_inference::types::CallOptions,
    ) -> nekos_inference::types::CallOptions {
        self.0.effective_options(options)
    }
    fn runtime(&self) -> Option<&nekos_inference::Runtime> {
        self.0.runtime()
    }
    fn cache_identity(&self) -> Option<String> {
        self.0.cache_identity()
    }
    fn backend_name(&self) -> &'static str {
        self.0.backend_name()
    }
    fn model_name(&self) -> &str {
        self.0.model_name()
    }
    fn complete_native(
        &self,
        mut request: nekos_inference::types::StructuredRequest,
    ) -> nekos_inference::types::CacheFuture<
        '_,
        nekos_inference::types::NativeOutput<serde_json::Value>,
    > {
        Box::pin(async move {
            if let Some(execution) = &self.1 {
                request.options = self.0.effective_options(request.options);
                let context = request.take_logical_context()?;
                return Ok(match execution {
                    Execution::History(rt) => rt.execute(request, &context).await?,
                    Execution::Fork(group) => {
                        group
                            .execute(
                                self.0.runtime().expect("bound fork runtime"),
                                request,
                                &context,
                            )
                            .await?
                    }
                }
                .into_native());
            }
            self.0.complete_native(request).await
        })
    }
    fn complete(
        &self,
        request: nekos_inference::types::StructuredRequest,
    ) -> nekos_inference::types::CacheFuture<
        '_,
        nekos_inference::types::ModelOutput<serde_json::Value>,
    > {
        Box::pin(async move { Ok(self.complete_native(request).await?.into_completion()) })
    }
}
