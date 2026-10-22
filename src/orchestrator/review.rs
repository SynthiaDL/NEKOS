//! Writer drafts, concurrent specialist audits, revisions and final verification.
use super::{PlannedWorld, trace::AttemptTrace};
use crate::Result;
use crate::components::balance::BalanceRecognition;
use crate::components::context::CommittedContext;
use crate::components::context::TurnContext;
use crate::components::review::auditing::Assessment;
use crate::components::review::auditing::AuditExecutor;
use crate::components::review::config::ReviewConfig;
use crate::components::review::feedback::ReviewFeedback;
use crate::components::review::requirements::RevisionDecision;
use crate::components::review::requirements::RevisionState;
use crate::components::review::verification::Verification;
use crate::components::writing::Writing;
use crate::components::writing::client::WriterOutput;
use crate::components::writing::config::WritingConfig;
use crate::components::writing::{RevisionInput, WritingInput};
use crate::inference::types::ModelContent;
use crate::inference::types::ModelMetrics;
use crate::inference::types::StructuredClient;
use crate::storage::Storage;

/// Workflow identity and deterministic boundary for this review attempt.
struct ReviewTurn<'a> {
    context: &'a CommittedContext,
    input: &'a str,
    request_id: &'a str,
    attempt_id: &'a str,
    sampling_key: String,
}
impl<'a> ReviewTurn<'a> {
    fn new(
        context: &'a CommittedContext,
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
            sampling_key: format!(
                "{}:{}",
                root,
                context.session.last_turn_id.as_deref().unwrap_or("initial")
            ),
        }
    }
    fn turn(&self) -> TurnContext<'a> {
        TurnContext::new(self.context, self.input, self.request_id, self.attempt_id)
    }
    fn writing<'b>(&'b self, world_input: &'b str) -> WritingInput<'b> {
        WritingInput {
            turn: self.turn(),
            world_input,
            sampling_key: &self.sampling_key,
        }
    }
}

pub(super) struct ReviewPipeline<'a, W, C, P> {
    pub(super) storage: &'a Storage,
    pub(super) clients: &'a super::Clients<W, C, P>,
    pub(super) workflow: &'a super::config::WorkflowConfig,
    pub(super) writer: &'a WritingConfig,
    pub(super) revision_writer: &'a WritingConfig,
    pub(super) review: &'a ReviewConfig,
}
mod audit;
mod draft;
mod revision;
mod verification;
use audit::Audited;
use draft::Drafted;
use verification::RevisionCheck;

impl<W: StructuredClient, C: StructuredClient, P> ReviewPipeline<'_, W, C, P> {
    pub(super) async fn generate_reviewed(
        &self,
        context: &CommittedContext,
        input: &str,
        request_id: &str,
        plan: Option<PlannedWorld>,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Reviewed> {
        let root = self.storage.root_session_id(&context.session.id).await?;
        let scope = ReviewTurn::new(context, input, request_id, trace.attempt_id(), &root);
        let mut feedback = ReviewFeedback::new(plan, context.transcript.len() + 1)?;
        let draft = self.generate_draft(&scope, &feedback, trace).await?;
        let audit = self
            .audit_draft(&scope, &mut feedback, &draft, trace)
            .await?;
        self.revise_and_verify(&scope, feedback, draft, audit, trace)
            .await
    }
}

/// Committed-turn result of the review pipeline.
pub(super) struct Reviewed {
    pub(super) plan: Option<PlannedWorld>,
    pub(super) writer_model: String,
    pub(super) proposal_rejections: Vec<crate::components::planning::RejectionRecord>,
    pub(super) draft: crate::components::writing::TurnDraft,
    pub(super) response: ModelContent,
    /// Balance labels of `draft`, when they were recognized on exactly this text.
    pub(super) balance_labels: Option<Vec<crate::components::balance::Label>>,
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

impl<W, C, P> ReviewPipeline<'_, W, C, P> {
    fn writing(&self) -> Writing<'_, W> {
        Writing {
            client: &self.clients.draft,
            prompt: self.writer,
            storage: self.storage,
        }
    }
    fn auditing<'a>(
        binding: &'a (C, crate::components::review::client::AuditFormat),
        prompt: &'a crate::components::review::config::AuditConfig,
    ) -> AuditExecutor<'a, C> {
        AuditExecutor {
            client: &binding.0,
            format: binding.1,
            prompt,
        }
    }
    fn balance(&self) -> Option<BalanceRecognition<'_>> {
        self.clients
            .balance
            .as_deref()
            .map(|client| BalanceRecognition {
                client,
                storage: self.storage,
            })
    }
    fn revision_writing(&self) -> Writing<'_, W> {
        Writing {
            client: &self.clients.revision,
            prompt: self.revision_writer,
            storage: self.storage,
        }
    }
    fn verification(&self) -> Verification<'_, C> {
        Verification {
            client: &self.clients.verification.0,
            format: self.clients.verification.1,
            prompt: &self.review.verification,
        }
    }
}
