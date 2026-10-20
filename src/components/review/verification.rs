//! Independent model operations; the workflow chooses when to run them.
use super::{
    context::ReviewTurn, feedback::ReviewFeedback, protocol::checked_verification,
    requirements::RevisionState,
};
use crate::{
    Result,
    components::review::{
        client::{CorrectorClient, CorrectorOutput},
        inputs::{corrector_context_input, verification_input},
        types::VerificationResult,
    },
    domain::narrative::TurnDraft,
    inference::types::{CallInput, InputPart},
    prompt_config::CorrectorPrompt,
};
pub(crate) struct Verification<'a, C> {
    pub(crate) client: &'a C,
    pub(crate) prompt: &'a CorrectorPrompt,
}
impl<C: CorrectorClient> Verification<'_, C> {
    pub(crate) async fn verify(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &ReviewFeedback<'_>,
        original: &TurnDraft,
        revised: &TurnDraft,
        state: &RevisionState,
    ) -> Result<CorrectorOutput<VerificationResult>> {
        let shared = corrector_context_input(scope.context, scope.committed_boundary, scope.input)
            + &feedback.authority;
        let context = scope.snapshot(
            "verification",
            self.prompt.verification_full_context,
            self.prompt.verification_window,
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
            &scope.verification_instructions,
            &scope.verification_question,
            &context,
        )
        .await
    }
}
