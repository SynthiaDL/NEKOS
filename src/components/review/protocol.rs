use crate::{
    inference::LogicalContext,
    llm::{CallInput, InputPart, ModelMetrics},
    role_client::{AuditTask, CorrectorClient, CorrectorOutput},
    runtime_types::AuditResult,
};
trait VerificationCall: CorrectorClient {
    async fn verify_task(
        &self,
        _task: AuditTask,
        i: &str,
        q: &str,
        c: &LogicalContext,
    ) -> crate::Result<CorrectorOutput<crate::runtime_types::VerificationResult>> {
        self.verify_context(i, q, c).await
    }
}
impl<C: CorrectorClient> VerificationCall for C {}
// Match the planner's bounded protocol-correction allowance. Normal successful
// audits still use one call; retries never become gameplay state or a new draw.
macro_rules! checked_feedback {
    ($name:ident, $method:ident, $ty:ty, $flag:ident, $revision_value:expr) => {
        pub(crate) async fn $name<C: CorrectorClient>(
            client: &C,
            task: AuditTask,
            proposals: &[crate::proposal_feedback::Proposal],
            instructions: &str,
            question: &str,
            context: &LogicalContext,
        ) -> crate::Result<CorrectorOutput<$ty>> {
            let mut repair = context.clone();
            let mut usage = crate::runtime_types::Usage::ZERO;
            let mut duration_ms = 0;
            let mut request_attempts = 0;
            let mut retry_wait_ms = 0;
            let instructions = if instructions.contains(crate::proposal_feedback::INSTRUCTIONS) { instructions.to_owned() } else { format!("{instructions}{}", crate::proposal_feedback::INSTRUCTIONS) };
            for round in 0..=2 {
                let result = client.$method(task, &instructions, question, &repair).await;
                let (error, rejected) = match result {
                    Ok(mut output) => {
                        usage += &output.usage;
                        duration_ms += output.metrics.duration_ms;
                        request_attempts += output.metrics.request_attempts;
                        retry_wait_ms += output.metrics.retry_wait_ms;
                        match crate::proposal_feedback::validate(&output.value.proposal_rejections, proposals, output.value.$flag == $revision_value) {
                            Ok(()) => {
                                output.usage = usage;
                                output.metrics = ModelMetrics { duration_ms, request_attempts, retry_wait_ms };
                                return Ok(output);
                            }
                            Err(error) => (error, serde_json::to_value(&output.value)?),
                        }
                    }
                    Err(error) => return Err(error),
                };
                if round == 2 { return Err(error); }
                tracing::warn!(%error, %rejected, round, "corrector proposal feedback protocol correction");
                repair.input = CallInput::Parts(vec![
                    InputPart::text(context.input.text()),
                    InputPart::text(format!("\nprotocol_correction: {}", serde_json::json!({"error":error.to_string(),"rejected_output":rejected}))),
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
    true
);
checked_feedback!(
    checked_verification,
    verify_task,
    crate::runtime_types::VerificationResult,
    passed,
    false
);
