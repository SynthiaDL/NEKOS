//! Schedule two independent checks over the same revision.
use super::{
    Assessment, AttemptTrace, NarrativeTurn, Result, ReviewWorldContext, RevisionState,
    TurnNarrativePipeline,
};
use crate::inference::types::StructuredClient;
pub(super) struct RevisionCheck<'a> {
    pub(super) original: &'a crate::components::writing::TurnDraft,
    pub(super) revised: &'a crate::components::writing::TurnDraft,
    pub(super) state: &'a RevisionState,
    pub(super) round: usize,
}
impl<W: StructuredClient, R: StructuredClient> TurnNarrativePipeline<'_, W, R> {
    pub(super) async fn verify_revision(
        &self,
        scope: &NarrativeTurn<'_>,
        world_context: &ReviewWorldContext,
        check: RevisionCheck<'_>,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<(
        crate::components::review::protocol::ReviewResult<
            crate::components::review::types::VerificationResult,
            crate::components::review::protocol::FeedbackChecked,
        >,
        Assessment,
    )> {
        let component = self.verification();
        let revision_continuity = self.revision_continuity();
        let turn = scope.turn();
        let (verification, continuity) = futures::join!(
            component.verify(
                &turn,
                world_context,
                check.original,
                check.revised,
                check.state
            ),
            revision_continuity.check(&turn, world_context, check.revised)
        );
        let stage = if check.round == 1 {
            "verification".into()
        } else {
            format!("verification_{}", check.round)
        };
        if let Ok(output) = &verification {
            trace
                .record_model_stage(
                    &stage,
                    self.verification_client.backend_name(),
                    self.verification_client.model_name(),
                    output,
                )
                .await?;
        }
        if let Ok(output) = &continuity {
            trace
                .record_model_stage(
                    &format!("revision_continuity_{}", check.round),
                    self.revision_continuity_client.backend_name(),
                    self.revision_continuity_client.model_name(),
                    output,
                )
                .await?;
        }
        let verification = verification?;
        let continuity = Assessment::from_revision_continuity(continuity?.value)?;
        Ok((verification.value, continuity))
    }
}
