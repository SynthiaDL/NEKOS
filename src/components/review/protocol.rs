use crate::components::planning::proposals::ProposalCatalog;
use crate::components::planning::proposals::Rejections;
use crate::components::planning::proposals::RejectionsChecked;
use crate::contracts::state::Unchecked;
#[derive(Debug, Clone)]
pub(crate) struct ReviewResult<T, State = Unchecked> {
    value: T,
    state: State,
}
#[derive(Debug, Clone)]
pub(crate) struct FeedbackChecked {
    rejections: Rejections<RejectionsChecked>,
}
impl<T, State> std::ops::Deref for ReviewResult<T, State> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.value
    }
}
impl<T: serde::Serialize, State> serde::Serialize for ReviewResult<T, State> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        self.value.serialize(s)
    }
}
impl<T> ReviewResult<T, FeedbackChecked> {
    pub(crate) fn into_parts(self) -> (T, Rejections<RejectionsChecked>) {
        (self.value, self.state.rejections)
    }
    pub(crate) fn rejections(&self) -> &Rejections<RejectionsChecked> {
        &self.state.rejections
    }
}
use crate::{
    components::review::{
        client::{AuditTask, CorrectorClient, CorrectorOutput},
        types::AuditResult,
    },
    inference::{
        LogicalContext,
        types::{CallInput, InputPart, ModelMetrics},
    },
};
// Match the planner's bounded protocol-correction allowance. Normal successful
// audits still use one call; retries never become gameplay state or a new draw.
macro_rules! checked_feedback {
    ($name:ident, $method:ident, $ty:ty, $flag:ident, $revision_value:expr $(, $task:ident)?) => {
        impl ReviewResult<$ty> {
            pub(crate) fn new(value: $ty) -> Self { Self { value, state: Unchecked } }
            pub(crate) fn check(self, proposals: &ProposalCatalog) -> crate::Result<ReviewResult<$ty, FeedbackChecked>> {
                let rejections = Rejections::new(self.value.proposal_rejections.clone()).check(proposals, self.value.$flag == $revision_value)?;
                Ok(ReviewResult { value: self.value, state: FeedbackChecked { rejections } })
            }
        }
        pub(crate) async fn $name<C: CorrectorClient>(
            client: &C,
            $( $task: AuditTask, )?
            proposals: &ProposalCatalog,
            instructions: &str,
            question: &str,
            context: &LogicalContext,
        ) -> crate::Result<CorrectorOutput<ReviewResult<$ty, FeedbackChecked>>> {
            let mut repair = context.clone();
            let mut usage = crate::contracts::Usage::ZERO;
            let mut duration_ms = 0;
            let mut request_attempts = 0;
            let mut retry_wait_ms = 0;
            for round in 0..=2 {
                let result = client.$method($( $task, )? instructions, question, &repair).await;
                let (error, rejected) = match result {
                    Ok(mut output) => {
                        usage += &output.usage;
                        duration_ms += output.metrics.duration_ms;
                        request_attempts += output.metrics.request_attempts;
                        retry_wait_ms += output.metrics.retry_wait_ms;
                        let raw = ReviewResult::<$ty>::new(output.value.clone());
                        match raw.check(proposals) {
                            Ok(checked) => {
                                output.usage = usage;
                                output.metrics = ModelMetrics { duration_ms, request_attempts, retry_wait_ms };
                                return Ok(output.map(|_| checked));
                            }
                            Err(error) => (error, serde_json::to_value(&output.value)?),
                        }
                    }
                    Err(error) => return Err(error),
                };
                if round == 2 { return Err(error.into()); }
                tracing::warn!(error = %format_args!("{error:#}"), %rejected, round, "corrector proposal feedback protocol correction");
                repair.input = CallInput::Parts(vec![
                    InputPart::text(context.input.text()),
                    InputPart::text(format!("\nprotocol_correction: {}", serde_json::json!({"error":format!("{error:#}"),"rejected_output":rejected}))),
                ]);
            }
            unreachable!()
        }
    }
}
checked_feedback!(
    checked_audit,
    audit_task,
    AuditResult,
    requires_revision,
    true,
    task
);
checked_feedback!(
    checked_verification,
    verify_context,
    crate::components::review::types::VerificationResult,
    passed,
    false
);
