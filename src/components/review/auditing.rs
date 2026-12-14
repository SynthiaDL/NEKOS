//! Typed audit evidence and aggregation of independent capability decisions.
use super::{
    client::ReviewOutput,
    config::{
        CheckedAuditConfig, CheckedReviewConfig, ReviewPrompts, SingleReviewConfig,
        VerificationConfig,
    },
    feedback::ReviewWorldContext,
    inputs::{VerificationCallInput, verification_call_input},
    protocol::{
        FeedbackChecked, ReviewResult, checked_audit, checked_continuity_audit,
        checked_verification,
    },
    requests::{AuditInput, audit_request, continuity_request},
    requirements::{Finding, RepairRequirements, RevisionState, merge_findings},
    types::{
        AuditOutcomeKind, CheckedAuditResult, CheckedContinuityAuditResult,
        CheckedVerificationResult,
    },
};
use crate::Result;
use crate::components::context::{SnapshotIsolation, TurnContext};
use crate::components::error::Error as ComponentError;
use crate::components::writing::CheckedTurnDraft;
use nekos_inference::types::StructuredClient;

pub(crate) enum Evidence {
    Continuity { elapsed_minutes: u32 },
    Character,
    General,
}
pub(crate) struct Assessment {
    pub(crate) finding: Finding,
    pub(crate) evidence: Evidence,
}
impl Assessment {
    pub(crate) fn from_output(
        config: CheckedAuditConfig<'_>,
        value: ReviewResult<CheckedAuditResult, FeedbackChecked>,
    ) -> Self {
        debug_assert_eq!(value.value().kind().task(), config.task);
        let evidence = match value.value().kind() {
            AuditOutcomeKind::Continuity { elapsed_minutes } => {
                Evidence::Continuity { elapsed_minutes }
            }
            AuditOutcomeKind::Character => Evidence::Character,
            AuditOutcomeKind::General => Evidence::General,
        };
        Self {
            finding: Finding::from_audit(config.id.as_str(), value),
            evidence,
        }
    }
    pub(crate) fn from_revision_continuity(
        value: ReviewResult<CheckedContinuityAuditResult, FeedbackChecked>,
    ) -> Self {
        let elapsed_minutes = value.value().elapsed_minutes();
        Self {
            finding: Finding::from_continuity_audit("revision_continuity", value),
            evidence: Evidence::Continuity { elapsed_minutes },
        }
    }
    pub(crate) fn elapsed_minutes(&self) -> Result<u32> {
        match self.evidence {
            Evidence::Continuity { elapsed_minutes } => Ok(elapsed_minutes),
            _ => Err(
                ComponentError::InvalidModelOutput("missing continuity assessment".into()).into(),
            ),
        }
    }
}

pub(crate) struct LocalDecisions {
    repetition_present: bool,
    findings: Vec<Finding>,
    notes: Vec<String>,
}
pub(crate) struct ReviewReport {
    pub(crate) elapsed_minutes: u32,
    pub(crate) repair: Option<RepairRequirements>,
}
impl ReviewReport {
    pub(crate) fn accept_unrevised(&self, draft: CheckedTurnDraft) -> CheckedTurnDraft {
        draft.with_elapsed_minutes(self.elapsed_minutes)
    }
}
pub(crate) async fn audit<R: StructuredClient>(
    client: &R,
    config: CheckedAuditConfig<'_>,
    turn: &TurnContext<'_>,
    world_context: &ReviewWorldContext,
    draft: &CheckedTurnDraft,
    previous: &mut Vec<ReviewOutput<serde_json::Value>>,
) -> Result<ReviewOutput<ReviewResult<CheckedAuditResult, FeedbackChecked>>> {
    let request = audit_request(
        config,
        AuditInput::from_turn(
            turn,
            draft,
            &world_context.review_world_input,
            &world_context.continuity_timing_input,
        ),
    );
    checked_audit(client, world_context.proposals(), request, previous).await
}
pub(crate) async fn check_revision_continuity<R: StructuredClient>(
    client: &R,
    config: &SingleReviewConfig,
    turn: &TurnContext<'_>,
    world_context: &ReviewWorldContext,
    draft: &CheckedTurnDraft,
    previous: &mut Vec<ReviewOutput<serde_json::Value>>,
) -> Result<ReviewOutput<ReviewResult<CheckedContinuityAuditResult, FeedbackChecked>>> {
    let request = continuity_request(
        config,
        AuditInput::from_turn(
            turn,
            draft,
            &world_context.review_world_input,
            &world_context.continuity_timing_input,
        ),
    );
    checked_continuity_audit(client, world_context.proposals(), request, previous).await
}
pub(crate) struct RevisionCheckInput<'a> {
    pub(crate) original: &'a CheckedTurnDraft,
    pub(crate) candidate: &'a CheckedTurnDraft,
    pub(crate) state: &'a RevisionState,
}

pub(crate) async fn verify<R: StructuredClient>(
    client: &R,
    config: &VerificationConfig,
    prompts: &ReviewPrompts,
    turn: &TurnContext<'_>,
    world_context: &ReviewWorldContext,
    check: &RevisionCheckInput<'_>,
    previous: &mut Vec<ReviewOutput<serde_json::Value>>,
) -> Result<ReviewOutput<ReviewResult<CheckedVerificationResult, FeedbackChecked>>> {
    let verification_requirements = check.state.verification(prompts);
    let input = verification_call_input(
        config,
        VerificationCallInput {
            context: turn.context,
            user_input: turn.input,
            world_context_text: &world_context.review_world_input,
            repair_instructions: &verification_requirements,
            original: check.original,
            previous: check.state.candidate(check.original),
            revised: check.candidate,
        },
    );
    let context = turn.snapshot_with_prefix_scope(
        "verification",
        config.history,
        config.prefix_scope.clone(),
        SnapshotIsolation::Strict,
        None,
        input,
    );
    checked_verification(
        client,
        world_context.proposals(),
        &crate::components::prompt::render_player_character(
            &config.instructions,
            &turn.context.session.player_character,
        ),
        context,
        previous,
    )
    .await
}
/// Review combines capability decisions without owning their detection or frequency rules.
pub(crate) fn decide_capabilities(
    config: &CheckedReviewConfig,
    player_character: &str,
    expression_tasks: Vec<crate::components::expression_tasks::policy::Decision>,
    repetition: Option<super::repetition::RepetitionAssessment>,
) -> LocalDecisions {
    let mut findings = Vec::new();
    let mut notes = Vec::new();
    for decision in expression_tasks {
        findings.push(Finding::adjustment(
            &format!("expression_task:{}", decision.task_id),
            decision.requires_revision(),
            decision.repair,
        ));
        if !decision.preservation.is_empty() {
            notes.push(decision.preservation);
        }
    }
    let repetition_present = repetition.is_some();
    if let Some(repetition) = repetition {
        let finding_intro = crate::components::prompt::render_player_character(
            &config.repetition.finding_intro,
            player_character,
        );
        let revision_guidance = crate::components::prompt::render_player_character(
            &config.repetition.revision_guidance,
            player_character,
        );
        findings.push(repetition.finding(&finding_intro, &revision_guidance));
    }
    LocalDecisions {
        repetition_present,
        findings,
        notes,
    }
}
impl ReviewReport {
    pub(crate) fn conclude(
        audits: Vec<Assessment>,
        config: &CheckedReviewConfig,
        player_character: &str,
        mut decisions: LocalDecisions,
        world_context: &mut ReviewWorldContext,
    ) -> Result<ReviewReport> {
        if config.repetition.is_active_for(player_character) != decisions.repetition_present {
            return Err(ComponentError::InvalidModelOutput(
                "repetition result must match explicit enabled configuration".into(),
            )
            .into());
        }
        // The workflow returns one assessment per checked task in configuration order.
        let elapsed_minutes = audits[config.continuity_index()].elapsed_minutes()?;
        let mut findings = audits.into_iter().map(|a| a.finding).collect::<Vec<_>>();
        findings.append(&mut decisions.findings);
        merge_findings(&findings, world_context)?;
        Ok(ReviewReport {
            elapsed_minutes,
            repair: RepairRequirements::new(
                findings,
                decisions.notes,
                world_context.new_rejections(),
            ),
        })
    }
}

#[cfg(test)]
#[path = "auditing_tests.rs"]
mod tests;
