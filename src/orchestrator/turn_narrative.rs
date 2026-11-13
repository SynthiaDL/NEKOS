//! Writer drafts, concurrent specialist audits, revisions and final verification.
use super::{PlannedWorld, trace::AttemptTrace};
use crate::Result;
use crate::components::context::StoryContext;
use crate::components::context::TurnContext;
use crate::components::review::auditing::Assessment;
use crate::components::review::auditing::AuditExecutor;
use crate::components::review::config::CheckedReviewConfig;
use crate::components::review::feedback::ReviewWorldContext;
use crate::components::review::requirements::RevisionDecision;
use crate::components::review::requirements::RevisionState;
use crate::components::review::verification::Verification;
use crate::components::writing::Writing;
use crate::components::writing::client::WriterOutput;
use crate::components::writing::config::CheckedWritingConfig;
use crate::components::writing::{RevisionInput, WritingInput};
use crate::inference::types::ModelContent;
use crate::inference::types::ModelMetrics;
use crate::inference::types::StructuredClient;
use crate::storage::Storage;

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
mod draft;
mod revision;
mod verification;
use audit::Audited;
use draft::Drafted;
use verification::RevisionCheck;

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
}

/// Generated turn narrative and associated state, ready for the outer workflow to commit.
pub(super) struct TurnNarrative {
    pub(super) plan: Option<PlannedWorld>,
    pub(super) writer_model: String,
    pub(super) proposal_rejections: Vec<crate::components::planning::RejectionRecord>,
    pub(super) draft: crate::components::writing::TurnDraft,
    pub(super) response: ModelContent,
    pub(super) expression_labels: Vec<crate::components::expression_tasks::CandidateCache>,
}

fn log_writer_completion(
    stage: &str,
    attempt_id: &str,
    revision_round: Option<usize>,
    output: &WriterOutput<crate::components::writing::TurnDraft>,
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

impl<W, R> TurnNarrativePipeline<'_, W, R> {
    fn writing(&self) -> Writing<'_, W> {
        Writing {
            client: self.draft_client,
            config: self.writer,
            storage: self.storage,
        }
    }
    fn auditing<'a>(
        client: &'a R,
        config: &'a crate::components::review::config::AuditConfig,
    ) -> AuditExecutor<'a, R> {
        AuditExecutor { client, config }
    }
    fn revision_writing(&self) -> Writing<'_, W> {
        Writing {
            client: self.revision_client,
            config: self.revision_writer,
            storage: self.storage,
        }
    }
    fn verification(&self) -> Verification<'_, R> {
        Verification {
            client: self.verification_client,
            config: &self.review.verification,
        }
    }
    fn revision_continuity(
        &self,
    ) -> crate::components::review::auditing::RevisionContinuity<'_, R> {
        crate::components::review::auditing::RevisionContinuity {
            client: self.revision_continuity_client,
            config: &self.review.revision_continuity,
        }
    }
}
