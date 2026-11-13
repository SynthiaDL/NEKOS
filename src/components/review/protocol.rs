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
    components::{
        planning::proposals::ProposalRejection,
        review::{
            client::{AuditTask, ReviewOutput, audit_task, verify_context},
            types::{AuditResult, VerificationResult},
        },
    },
    inference::{
        LogicalContext,
        types::{CallInput, InputPart, ModelMetrics, ModelOutput},
    },
};

pub(crate) trait ProposalFeedbackPayload: serde::Serialize + Sized {
    fn proposal_rejections(&self) -> &[ProposalRejection];
    fn requires_revision(&self) -> bool;
}

impl ProposalFeedbackPayload for AuditResult {
    fn proposal_rejections(&self) -> &[ProposalRejection] {
        &self.proposal_rejections
    }
    fn requires_revision(&self) -> bool {
        self.requires_revision
    }
}

impl ProposalFeedbackPayload for VerificationResult {
    fn proposal_rejections(&self) -> &[ProposalRejection] {
        &self.proposal_rejections
    }
    fn requires_revision(&self) -> bool {
        !self.passed
    }
}

impl<T: ProposalFeedbackPayload> ReviewResult<T> {
    pub(crate) fn new(value: T) -> Self {
        Self {
            value,
            state: Unchecked,
        }
    }
    pub(crate) fn check(
        self,
        proposals: &ProposalCatalog,
    ) -> std::result::Result<ReviewResult<T, FeedbackChecked>, (crate::Error, Self)> {
        let rejections = match Rejections::new(self.value.proposal_rejections().to_vec())
            .check(proposals, self.value.requires_revision())
        {
            Ok(rejections) => rejections,
            Err(error) => return Err((error.into(), self)),
        };
        Ok(ReviewResult {
            value: self.value,
            state: FeedbackChecked { rejections },
        })
    }
}

trait ReviewCall<T: ProposalFeedbackPayload> {
    async fn execute(&self, context: &LogicalContext) -> crate::Result<ReviewOutput<T>>;
}

struct AuditCall<'a, R: ?Sized> {
    client: &'a R,
    task: AuditTask,
    instructions: &'a str,
    question: &'a str,
}

impl<R: StructuredClient + ?Sized> ReviewCall<AuditResult> for AuditCall<'_, R> {
    async fn execute(&self, context: &LogicalContext) -> crate::Result<ReviewOutput<AuditResult>> {
        audit_task(
            self.client,
            self.task,
            self.instructions,
            self.question,
            context,
        )
        .await
    }
}

struct VerificationCall<'a, R: ?Sized> {
    client: &'a R,
    instructions: &'a str,
    question: &'a str,
}

impl<R: StructuredClient + ?Sized> ReviewCall<VerificationResult> for VerificationCall<'_, R> {
    async fn execute(
        &self,
        context: &LogicalContext,
    ) -> crate::Result<ReviewOutput<VerificationResult>> {
        verify_context(self.client, self.instructions, self.question, context).await
    }
}

// Match the planner's bounded protocol-correction allowance. Normal successful
// audits still use one call; retries never become gameplay state or a new draw.
async fn execute_with_feedback_check<T: ProposalFeedbackPayload, C: ReviewCall<T>>(
    proposals: &ProposalCatalog,
    context: LogicalContext,
    call: C,
) -> crate::Result<ReviewOutput<ReviewResult<T, FeedbackChecked>>> {
    let mut repair = context;
    let mut original_input = None;
    let mut usage = crate::contracts::Usage::ZERO;
    let mut duration_ms = 0;
    let mut request_attempts = 0;
    let mut retry_wait_ms = 0;
    for round in 0..=2 {
        let (error, rejected) = match call.execute(&repair).await {
            Ok(output) => {
                usage += &output.usage;
                duration_ms += output.metrics.duration_ms;
                request_attempts += output.metrics.request_attempts;
                retry_wait_ms += output.metrics.retry_wait_ms;
                let raw = ReviewResult::new(output.value);
                match raw.check(proposals) {
                    Ok(checked) => {
                        return Ok(ModelOutput {
                            value: checked,
                            usage,
                            metrics: ModelMetrics {
                                duration_ms,
                                request_attempts,
                                retry_wait_ms,
                            },
                            input: output.input,
                            context: output.context,
                        });
                    }
                    Err((error, raw)) => (error, serde_json::to_value(&raw.value)?),
                }
            }
            Err(error) => return Err(error),
        };
        if round == 2 {
            return Err(error);
        }
        tracing::warn!(
            error = %format_args!("{error:#}"),
            %rejected,
            round,
            "review proposal feedback protocol correction"
        );
        let original = original_input.get_or_insert_with(|| {
            match std::mem::replace(&mut repair.input, CallInput::Text(String::new())) {
                CallInput::Text(text) => text,
                input @ CallInput::Parts(_) => input.text().into_owned(),
            }
        });
        repair.input = CallInput::Parts(vec![
            InputPart::text(original.as_str()),
            InputPart::text(format!(
                "\nprotocol_correction: {}",
                serde_json::json!({
                    "error": format!("{error:#}"),
                    "rejected_output": rejected,
                })
            )),
        ]);
    }
    unreachable!()
}

pub(crate) async fn checked_audit<R: StructuredClient>(
    client: &R,
    proposals: &ProposalCatalog,
    request: super::requests::AuditRequest,
) -> crate::Result<ReviewOutput<ReviewResult<AuditResult, FeedbackChecked>>> {
    execute_with_feedback_check(
        proposals,
        request.context,
        AuditCall {
            client,
            task: request.task,
            instructions: &request.instructions,
            question: &request.question,
        },
    )
    .await
}

pub(crate) async fn checked_verification<R: StructuredClient>(
    client: &R,
    proposals: &ProposalCatalog,
    instructions: &str,
    question: &str,
    context: LogicalContext,
) -> crate::Result<ReviewOutput<ReviewResult<VerificationResult, FeedbackChecked>>> {
    execute_with_feedback_check(
        proposals,
        context,
        VerificationCall {
            client,
            instructions,
            question,
        },
    )
    .await
}
