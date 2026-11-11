//! Independent model operations; the workflow chooses when to run them.
use super::protocol::{FeedbackChecked, ReviewResult};
use super::{
    feedback::ReviewWorldContext, protocol::checked_verification, requirements::RevisionState,
};
use crate::Result;
use crate::components::review::client::ReviewOutput;
use crate::components::review::config::VerificationConfig;
use crate::components::review::inputs::review_context_input;
use crate::components::review::inputs::verification_input;
use crate::components::review::types::VerificationResult;
use crate::components::writing::TurnDraft;
use crate::inference::types::CallInput;
use crate::inference::types::InputPart;
use crate::inference::types::StructuredClient;
pub(crate) struct Verification<'a, R> {
    pub(crate) client: &'a R,
    pub(crate) config: &'a VerificationConfig,
}
impl<R: StructuredClient> Verification<'_, R> {
    pub(crate) async fn verify(
        &self,
        scope: &crate::components::context::TurnContext<'_>,
        world_context: &ReviewWorldContext,
        original: &TurnDraft,
        revised: &TurnDraft,
        state: &RevisionState,
    ) -> Result<ReviewOutput<ReviewResult<VerificationResult, FeedbackChecked>>> {
        let shared =
            review_context_input(scope.context, scope.context.transcript.len(), scope.input)
                + &world_context.review_world_input;
        let context = scope.snapshot(
            "verification",
            self.config.history,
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
            world_context.proposals(),
            &crate::components::prompt::render_player_character(
                &self.config.instructions,
                &scope.context.session.player_character,
            ),
            &crate::components::prompt::render_player_character(
                &self.config.question,
                &scope.context.session.player_character,
            ),
            context,
        )
        .await
    }
}
