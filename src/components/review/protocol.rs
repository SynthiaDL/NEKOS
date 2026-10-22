use crate::components::planning::proposals::ProposalCatalog;
use crate::components::planning::proposals::Rejections;
use crate::components::planning::proposals::RejectionsChecked;
use crate::contracts::state::Unchecked;
use crate::inference::types::StructuredClient;
#[derive(Debug, Clone)]
pub(crate) struct ReviewResult<T, State = Unchecked> {
    value: T,
    state: State,
}
#[derive(Debug, Clone)]
pub(crate) struct FeedbackChecked {
    rejections: Rejections<RejectionsChecked>,
}
impl<T: serde::Serialize, State> serde::Serialize for ReviewResult<T, State> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        self.value.serialize(s)
    }
}
impl<T> ReviewResult<T, FeedbackChecked> {
    pub(crate) fn value(&self) -> &T {
        &self.value
    }

    pub(crate) fn into_parts(self) -> (T, Rejections<RejectionsChecked>) {
        (self.value, self.state.rejections)
    }
}
use crate::{
    components::review::{
        client::{AuditFormat, AuditTask, CorrectorOutput},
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
            pub(crate) fn check(self, proposals: &ProposalCatalog) -> std::result::Result<ReviewResult<$ty, FeedbackChecked>, (crate::Error, Self)> {
                let rejections = match Rejections::new(self.value.proposal_rejections.clone()).check(proposals, self.value.$flag == $revision_value) {
                    Ok(rejections) => rejections,
                    Err(error) => return Err((error.into(), self)),
                };
                Ok(ReviewResult { value: self.value, state: FeedbackChecked { rejections } })
            }
        }
        pub(crate) async fn $name<C: StructuredClient>(
            client: &C,
            format: AuditFormat,
            $( $task: AuditTask, )?
            proposals: &ProposalCatalog,
            instructions: &str,
            question: &str,
            context: LogicalContext,
        ) -> crate::Result<CorrectorOutput<ReviewResult<$ty, FeedbackChecked>>> {
            let mut repair = context;
            let mut original_input = None;
            let mut usage = crate::contracts::Usage::ZERO;
            let mut duration_ms = 0;
            let mut request_attempts = 0;
            let mut retry_wait_ms = 0;
            for round in 0..=2 {
                let result = crate::components::review::client::$method(client, format, $( $task, )? instructions, question, &repair).await;
                let (error, rejected) = match result {
                    Ok(output) => {
                        usage += &output.usage;
                        duration_ms += output.metrics.duration_ms;
                        request_attempts += output.metrics.request_attempts;
                        retry_wait_ms += output.metrics.retry_wait_ms;
                        let raw = ReviewResult::<$ty>::new(output.value);
                        match raw.check(proposals) {
                            Ok(checked) => {
                                return Ok(crate::inference::types::ModelOutput {
                                    value: checked,
                                    usage,
                                    metrics: ModelMetrics { duration_ms, request_attempts, retry_wait_ms },
                                    context: output.context,
                                });
                            }
                            Err((error, raw)) => (error, serde_json::to_value(&raw.value)?),
                        }
                    }
                    Err(error) => return Err(error),
                };
                if round == 2 { return Err(error); }
                tracing::warn!(error = %format_args!("{error:#}"), %rejected, round, "corrector proposal feedback protocol correction");
                let original = original_input.get_or_insert_with(|| match std::mem::replace(&mut repair.input, CallInput::Text(String::new())) {
                    CallInput::Text(text) => text,
                    input @ CallInput::Parts(_) => input.text().into_owned(),
                });
                repair.input = CallInput::Parts(vec![
                    InputPart::text(original.as_str()),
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
