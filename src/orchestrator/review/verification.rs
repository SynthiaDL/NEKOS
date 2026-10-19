//! Independent verification and continuity checks over the same revision.
use super::{
    AttemptTrace, AuditResult, CallInput, CorrectorClient, InputPart, Result, ReviewFeedback,
    ReviewPipeline, ReviewTurn, RevisionState, WriterClient, audit_input, checked_audit,
    checked_verification, corrector_context_input, corrector_shared_input, render_player_character,
    verification_input,
};
pub(super) struct RevisionCheck<'a> {
    pub(super) original: &'a crate::runtime_types::TurnDraft,
    pub(super) revised: &'a crate::runtime_types::TurnDraft,
    pub(super) state: &'a RevisionState,
    pub(super) round: usize,
}
impl<W: WriterClient, C: CorrectorClient> ReviewPipeline<'_, W, C> {
    pub(super) async fn verify_revision(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &ReviewFeedback<'_>,
        check: RevisionCheck<'_>,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<(crate::runtime_types::VerificationResult, AuditResult)> {
        let context = scope.context;
        let input = scope.input;
        let committed_boundary = scope.committed_boundary;
        let corrector_instructions = &scope.corrector_instructions;
        let verification_instructions = &scope.verification_instructions;
        let round = check.round;
        let verification_shared =
            corrector_context_input(context, committed_boundary, input) + &feedback.authority;
        let verification_context = scope.full_snapshot(
            "verification",
            self.prompts.corrector.sliding_window_turns,
            CallInput::Parts(vec![
                InputPart::cached(&verification_shared),
                InputPart::text(verification_input(
                    &check.state.active.hard,
                    check.original,
                    &check.state.candidate,
                    check.revised,
                )),
            ]),
        );
        let continuity_prompt = &self.prompts.corrector.audits[0];
        let continuity_question = render_player_character(
            &continuity_prompt.question,
            &context.session.player_character,
        );
        let revised_shared =
            corrector_shared_input(context, committed_boundary, input, check.revised)
                + &feedback.authority;
        let continuity_context = scope.full_snapshot(
            "audit:continuity_reality",
            self.prompts.corrector.sliding_window_turns,
            CallInput::Parts(vec![
                InputPart::cached(&revised_shared),
                InputPart::text(audit_input()),
            ]),
        );
        // Both checks read this revision independently. Preserve both
        // results for diagnostics; committing still requires both to pass.
        let (verification, continuity) = futures::join!(
            checked_verification(
                self.corrector,
                &feedback.proposals,
                corrector_instructions,
                verification_instructions,
                &verification_context
            ),
            checked_audit(
                self.corrector,
                &feedback.proposals,
                corrector_instructions,
                &continuity_question,
                &continuity_context
            ),
        );
        let verification_stage = if check.round == 1 {
            "verification".to_owned()
        } else {
            format!("verification_{round}")
        };
        if let Ok(output) = &verification {
            trace
                .record_model_stage(
                    &verification_stage,
                    self.corrector.backend_name(),
                    self.corrector.model_name(),
                    output,
                )
                .await?;
        }
        if let Ok(output) = &continuity {
            trace
                .record_model_stage(
                    &format!("revision_continuity_{round}"),
                    self.corrector.backend_name(),
                    self.corrector.model_name(),
                    output,
                )
                .await?;
        }
        let verification = verification?;
        let continuity = continuity?;
        Ok((verification.value, continuity.value))
    }
}
