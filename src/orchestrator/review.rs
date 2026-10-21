//! Writer drafts, concurrent specialist audits, revisions and final verification.
use super::{PlannedWorld, trace::AttemptTrace};
use crate::{
    Result,
    components::review::config::{ReviewConfig, WritingConfig},
    components::review::{
        auditing::{Assessment, AuditExecutor},
        balance::BalanceRecognition,
        client::{CorrectorClient, WriterClient, WriterOutput},
        context::ReviewTurn,
        feedback::ReviewFeedback,
        requirements::{RevisionDecision, RevisionState},
        verification::Verification,
        writing::Writing,
    },
    domain::turns::CommittedContext,
    inference::types::{ModelContent, ModelMetrics},
    storage::Storage,
};

pub(super) struct ReviewPipeline<'a, W, C> {
    pub(super) storage: &'a Storage,
    pub(super) clients: &'a super::Clients<W, C>,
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

impl<W: WriterClient, C: CorrectorClient> ReviewPipeline<'_, W, C> {
    pub(super) async fn generate_reviewed(
        &self,
        context: &CommittedContext,
        input: &str,
        request_id: &str,
        plan: Option<&PlannedWorld>,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Reviewed> {
        let root = self.storage.root_session_id(&context.session.id).await?;
        let scope = ReviewTurn::new(
            context,
            input,
            request_id,
            trace.attempt_id(),
            &root,
            self.review.balance.history_window,
        );
        let mut feedback = ReviewFeedback::new(
            plan.map(|p| &p.inputs),
            plan.map(|p| &p.snapshot),
            context.transcript.len() + 1,
        )?;
        let draft = self.generate_draft(&scope, &feedback, trace).await?;
        let audit = self
            .audit_draft(&scope, &mut feedback, &draft, trace)
            .await?;
        self.revise_and_verify(&scope, &mut feedback, draft, audit, trace)
            .await
    }
}

/// Committed-turn result of the review pipeline.
pub(super) struct Reviewed {
    pub(super) writer_model: String,
    pub(super) proposal_rejections: Vec<crate::domain::proposal_feedback::RejectionRecord>,
    pub(super) draft: crate::domain::narrative::TurnDraft,
    pub(super) response: ModelContent,
    /// Balance labels of `draft`, when they were recognized on exactly this text.
    pub(super) balance_labels: Option<Vec<crate::domain::balance::Label>>,
}

fn log_writer_completion(
    stage: &str,
    attempt_id: &str,
    revision_round: Option<usize>,
    output: &WriterOutput<crate::domain::narrative::TurnDraft>,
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

impl<W, C> ReviewPipeline<'_, W, C> {
    fn writing(&self) -> Writing<'_, W> {
        Writing {
            client: &*self.clients.draft,
            prompt: self.writer,
            storage: self.storage,
        }
    }
    fn auditing<'a>(&'a self, client: &'a C) -> AuditExecutor<'a, C> {
        AuditExecutor {
            client,
            prompt: self.review,
        }
    }
    fn balance(&self) -> Option<BalanceRecognition<'_>> {
        self.clients
            .balance
            .as_deref()
            .map(|client| BalanceRecognition {
                corrector: client,
                storage: self.storage,
            })
    }
    fn revision_writing(&self) -> Writing<'_, W> {
        Writing {
            client: &*self.clients.revision,
            prompt: self.revision_writer,
            storage: self.storage,
        }
    }
    fn verification(&self) -> Verification<'_, C> {
        Verification {
            client: &*self.clients.verification,
            prompt: self.review,
        }
    }
}
