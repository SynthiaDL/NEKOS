//! Independent model operations; the workflow chooses when to run them.
use super::protocol::{FeedbackChecked, ReviewResult};
use super::{
    feedback::ReviewFeedback, protocol::checked_verification, requirements::RevisionState,
};
use crate::Result;
use crate::components::review::client::AuditFormat;
use crate::components::review::client::CorrectorOutput;
use crate::components::review::config::VerificationConfig;
use crate::components::review::inputs::corrector_context_input;
use crate::components::review::inputs::verification_input;
use crate::components::review::types::VerificationResult;
use crate::components::writing::TurnDraft;
use crate::inference::types::CallInput;
use crate::inference::types::InputPart;
use crate::inference::types::StructuredClient;
pub(crate) struct Verification<'a, C> {
    pub(crate) client: &'a C,
    pub(crate) format: AuditFormat,
    pub(crate) prompt: &'a VerificationConfig,
}
impl<C: StructuredClient> Verification<'_, C> {
    pub(crate) async fn verify(
        &self,
        scope: &crate::components::context::TurnContext<'_>,
        feedback: &ReviewFeedback,
        original: &TurnDraft,
        revised: &TurnDraft,
        state: &RevisionState,
    ) -> Result<CorrectorOutput<ReviewResult<VerificationResult, FeedbackChecked>>> {
        let shared =
            corrector_context_input(scope.context, scope.context.transcript.len(), scope.input)
                + &feedback.review_world_input;
        let context = scope.snapshot(
            "verification",
            self.prompt.history,
            CallInput::Parts(vec![
                InputPart::cached(shared),
                InputPart::text(verification_input(
                    &state.verification(),
                    original,
                    state.candidate(original),
                    revised,
                )),
            ]),
        );
        checked_verification(
            self.client,
            self.format,
            feedback.proposals(),
            &crate::components::prompt::render_player_character(
                &self.prompt.instructions,
                &scope.context.session.player_character,
            ),
            &crate::components::prompt::render_player_character(
                &self.prompt.question,
                &scope.context.session.player_character,
            ),
            context,
        )
        .await
    }
}
