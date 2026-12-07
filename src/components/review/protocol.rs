//! Review wire decoding and proposal-feedback validation boundary.
//! Raw wire DTOs stay private to this module.
use crate::components::{
    planning::proposals::{ProposalCatalog, ProposalRejection, Rejections, RejectionsChecked},
    review::{
        client::{AuditTask, ReviewOutput, audit_task, continuity_audit_task, verify_context},
        types::{
            AuditResult, AuditResultData, CheckedAuditResult, CheckedContinuityAuditResult,
            CheckedVerificationResult, VerificationResult, VerificationResultData,
        },
    },
};
use nekos_contracts::state::Unchecked;
use nekos_inference::{
    LogicalContext,
    types::{CallInput, InputPart, ModelOutput, StructuredClient},
};
use schemars::schema_for;
use serde_json::Value;

// Common audit response; provider strictness is enforced on its schema.
// Wire DTOs accept metadata and tool extensions that their request schema permits,
// and omit `///` doc comments so internal notes never leak into model schemas.
#[derive(Debug, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
struct AuditWire {
    #[serde(default)]
    proposal_rejections: Vec<ProposalRejection>,
    requires_revision: bool,
    review: String,
}

// Continuity audits must provide the narrative's elapsed time as a non-null integer.
#[derive(Debug, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
struct ContinuityAuditWire {
    #[serde(default)]
    proposal_rejections: Vec<ProposalRejection>,
    requires_revision: bool,
    review: String,
    elapsed_minutes: u32,
}

pub(super) fn audit_schema(task: AuditTask) -> crate::Result<Value> {
    Ok(match task {
        AuditTask::General | AuditTask::Character => serde_json::to_value(schema_for!(AuditWire))?,
        AuditTask::Continuity => serde_json::to_value(schema_for!(ContinuityAuditWire))?,
    })
}

pub(super) fn verification_schema() -> crate::Result<Value> {
    Ok(serde_json::to_value(schema_for!(AuditWire))?)
}

pub(super) fn decode_audit(task: AuditTask, value: Value) -> crate::Result<CheckedAuditResult> {
    match task {
        AuditTask::General | AuditTask::Character => {
            let wire: AuditWire = serde_json::from_value(value)?;
            Ok(AuditResult::new(AuditResultData {
                proposal_rejections: wire.proposal_rejections,
                requires_revision: wire.requires_revision,
                review: wire.review,
                elapsed_minutes: None,
            })
            .check(task)?)
        }
        AuditTask::Continuity => Ok(decode_continuity_audit(value)?.into_audit_checked()),
    }
}

pub(super) fn decode_continuity_audit(value: Value) -> crate::Result<CheckedContinuityAuditResult> {
    let wire: ContinuityAuditWire = serde_json::from_value(value)?;
    Ok(AuditResult::new(AuditResultData {
        proposal_rejections: wire.proposal_rejections,
        requires_revision: wire.requires_revision,
        review: wire.review,
        elapsed_minutes: Some(wire.elapsed_minutes),
    })
    .check_continuity()?)
}

pub(super) fn decode_verification(value: Value) -> crate::Result<CheckedVerificationResult> {
    let wire: AuditWire = serde_json::from_value(value)?;
    Ok(VerificationResult::new(VerificationResultData {
        proposal_rejections: wire.proposal_rejections,
        passed: !wire.requires_revision,
        review: wire.review,
    })
    .check())
}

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

pub(crate) trait ProposalFeedbackPayload: serde::Serialize + Sized {
    fn proposal_rejections(&self) -> &[ProposalRejection];
    fn requires_revision(&self) -> bool;
}

impl ProposalFeedbackPayload for CheckedAuditResult {
    fn proposal_rejections(&self) -> &[ProposalRejection] {
        &self.proposal_rejections
    }
    fn requires_revision(&self) -> bool {
        self.requires_revision
    }
}

impl ProposalFeedbackPayload for CheckedContinuityAuditResult {
    fn proposal_rejections(&self) -> &[ProposalRejection] {
        &self.proposal_rejections
    }
    fn requires_revision(&self) -> bool {
        self.requires_revision
    }
}

impl ProposalFeedbackPayload for CheckedVerificationResult {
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
}

impl<R: StructuredClient + ?Sized> ReviewCall<CheckedAuditResult> for AuditCall<'_, R> {
    async fn execute(
        &self,
        context: &LogicalContext,
    ) -> crate::Result<ReviewOutput<CheckedAuditResult>> {
        audit_task(self.client, self.task, self.instructions, context).await
    }
}

struct ContinuityAuditCall<'a, R: ?Sized> {
    client: &'a R,
    instructions: &'a str,
}

impl<R: StructuredClient + ?Sized> ReviewCall<CheckedContinuityAuditResult>
    for ContinuityAuditCall<'_, R>
{
    async fn execute(
        &self,
        context: &LogicalContext,
    ) -> crate::Result<ReviewOutput<CheckedContinuityAuditResult>> {
        continuity_audit_task(self.client, self.instructions, context).await
    }
}

struct VerificationCall<'a, R: ?Sized> {
    client: &'a R,
    instructions: &'a str,
}

impl<R: StructuredClient + ?Sized> ReviewCall<CheckedVerificationResult>
    for VerificationCall<'_, R>
{
    async fn execute(
        &self,
        context: &LogicalContext,
    ) -> crate::Result<ReviewOutput<CheckedVerificationResult>> {
        verify_context(self.client, self.instructions, context).await
    }
}

// Match the planner's bounded protocol-correction allowance. Normal successful
// audits still use one call; retries never become gameplay state or a new draw.
async fn execute_with_feedback_check<T: ProposalFeedbackPayload, C: ReviewCall<T>>(
    proposals: &ProposalCatalog,
    context: LogicalContext,
    call: C,
    previous: &mut Vec<ModelOutput<serde_json::Value>>,
) -> crate::Result<ReviewOutput<ReviewResult<T, FeedbackChecked>>> {
    let mut repair = context;
    let mut original_input = None;
    for round in 0..=2 {
        let (error, rejected) = match call.execute(&repair).await {
            Ok(output) => {
                let raw = ReviewResult::new(output.value);
                match raw.check(proposals) {
                    Ok(checked) => {
                        return Ok(ModelOutput {
                            value: checked,
                            usage: output.usage,
                            metrics: output.metrics,
                            input: output.input,
                            context: output.context,
                        });
                    }
                    Err((error, raw)) => {
                        let value = serde_json::to_value(&raw.value)?;
                        previous.push(ModelOutput {
                            value: value.clone(),
                            usage: output.usage,
                            metrics: output.metrics,
                            input: output.input,
                            context: (),
                        });
                        (error, value)
                    }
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
    previous: &mut Vec<ModelOutput<serde_json::Value>>,
) -> crate::Result<ReviewOutput<ReviewResult<CheckedAuditResult, FeedbackChecked>>> {
    execute_with_feedback_check(
        proposals,
        request.context,
        AuditCall {
            client,
            task: request.task,
            instructions: &request.instructions,
        },
        previous,
    )
    .await
}

pub(crate) async fn checked_continuity_audit<R: StructuredClient>(
    client: &R,
    proposals: &ProposalCatalog,
    request: super::requests::AuditRequest,
    previous: &mut Vec<ModelOutput<serde_json::Value>>,
) -> crate::Result<ReviewOutput<ReviewResult<CheckedContinuityAuditResult, FeedbackChecked>>> {
    debug_assert_eq!(request.task, AuditTask::Continuity);
    execute_with_feedback_check(
        proposals,
        request.context,
        ContinuityAuditCall {
            client,
            instructions: &request.instructions,
        },
        previous,
    )
    .await
}

pub(crate) async fn checked_verification<R: StructuredClient>(
    client: &R,
    proposals: &ProposalCatalog,
    instructions: &str,
    context: LogicalContext,
    previous: &mut Vec<ModelOutput<serde_json::Value>>,
) -> crate::Result<ReviewOutput<ReviewResult<CheckedVerificationResult, FeedbackChecked>>> {
    execute_with_feedback_check(
        proposals,
        context,
        VerificationCall {
            client,
            instructions,
        },
        previous,
    )
    .await
}

#[cfg(test)]
mod proposal_tests {
    use super::{AuditTask, decode_audit, decode_verification};

    #[test]
    fn shared_wires_preserve_rejection_feedback() {
        let rejection = serde_json::json!({"proposal_ref":"payoff:h:turn-3","scope":"current_proposal", "faulty_premise":"approval refutes complaint", "basis":"distinct claims", "future_impact":null});
        let payload = serde_json::json!({"requires_revision":true,"review":"repair", "proposal_rejections":[rejection]});
        let audit = decode_audit(AuditTask::General, payload.clone()).unwrap();
        assert_eq!(audit.proposal_rejections.len(), 1);
        let verification = decode_verification(payload).unwrap();
        assert!(!verification.passed);
        assert_eq!(audit.proposal_rejections, verification.proposal_rejections);
    }
}
