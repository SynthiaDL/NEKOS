//! Independent model operations; the workflow chooses when to run them.
use super::protocol::{FeedbackChecked, ReviewResult};
use super::{
    context::ReviewTurn, feedback::ReviewFeedback, protocol::checked_verification,
    requirements::RevisionState,
};
use crate::{
    Result,
    components::review::config::ReviewConfig,
    components::review::{
        client::{CorrectorClient, CorrectorOutput},
        inputs::{corrector_context_input, verification_input},
        types::VerificationResult,
    },
    domain::narrative::TurnDraft,
    inference::types::{CallInput, InputPart},
};
pub(crate) struct Verification<'a, C> {
    pub(crate) client: &'a C,
    pub(crate) prompt: &'a ReviewConfig,
}
impl<C: CorrectorClient> Verification<'_, C> {
    pub(crate) async fn verify(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &ReviewFeedback<'_>,
        original: &TurnDraft,
        revised: &TurnDraft,
        state: &RevisionState,
    ) -> Result<CorrectorOutput<ReviewResult<VerificationResult, FeedbackChecked>>> {
        let shared =
            corrector_context_input(scope.context, scope.committed_history_len, scope.input)
                + &feedback.review_world_input;
        let context = scope.snapshot(
            "verification",
            self.prompt.verification.history,
            CallInput::Parts(vec![
                InputPart::cached(shared),
                InputPart::text(verification_input(
                    &state.verification(),
                    original,
                    &state.candidate,
                    revised,
                )),
            ]),
        );
        checked_verification(
            self.client,
            &feedback.proposals,
            &crate::components::prompt::render_player_character(
                &self.prompt.verification.instructions,
                &scope.context.session.player_character,
            ),
            &crate::components::prompt::render_player_character(
                &self.prompt.verification.question,
                &scope.context.session.player_character,
            ),
            &context,
        )
        .await
    }
}
