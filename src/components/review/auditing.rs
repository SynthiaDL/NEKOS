//! Typed audit evidence and aggregation of independent capability decisions.
use super::{
    client::{AuditTask, ReviewOutput},
    config::{
        AuditConfig, CheckedReviewConfig, ReviewPrompts, SingleReviewConfig, VerificationConfig,
    },
    feedback::ReviewWorldContext,
    inputs::{review_context_input, verification_input},
    protocol::{FeedbackChecked, ReviewResult, checked_audit, checked_verification},
    requests::{AuditInput, audit_request, continuity_request},
    requirements::{Finding, RepairRequirements, RevisionState, merge_findings},
    types::{AuditResult, VerificationResult},
};
use crate::Result;
use crate::components::context::{SnapshotIsolation, TurnContext};
use crate::components::error::Error as ComponentError;
use crate::components::writing::CheckedTurnDraft;
use nekos_inference::types::{CallInput, InputPart, StructuredClient};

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
        config: &AuditConfig,
        value: ReviewResult<AuditResult, FeedbackChecked>,
    ) -> Result<Self> {
        let evidence = match config.task {
            AuditTask::Continuity => Evidence::Continuity {
                elapsed_minutes: value.value().elapsed_minutes.ok_or_else(|| {
                    ComponentError::InvalidModelOutput(format!(
                        "{} continuity audit did not return elapsed_minutes",
                        config.id
                    ))
                })?,
            },
            AuditTask::Character => Evidence::Character,
            AuditTask::General => Evidence::General,
        };
        Ok(Self {
            finding: Finding::from_audit(config.id.as_str(), value),
            evidence,
        })
    }
    pub(crate) fn from_revision_continuity(
        value: ReviewResult<AuditResult, FeedbackChecked>,
    ) -> Result<Self> {
        let elapsed_minutes = value.value().elapsed_minutes.ok_or_else(|| {
            ComponentError::InvalidModelOutput(
                "revision_continuity continuity audit did not return elapsed_minutes".into(),
            )
        })?;
        Ok(Self {
            finding: Finding::from_audit("revision_continuity", value),
            evidence: Evidence::Continuity { elapsed_minutes },
        })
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
    config: &AuditConfig,
    turn: &TurnContext<'_>,
    world_context: &ReviewWorldContext,
    draft: &CheckedTurnDraft,
    previous: &mut Vec<ReviewOutput<serde_json::Value>>,
) -> Result<ReviewOutput<ReviewResult<AuditResult, FeedbackChecked>>> {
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
) -> Result<ReviewOutput<ReviewResult<AuditResult, FeedbackChecked>>> {
    let request = continuity_request(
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
) -> Result<ReviewOutput<ReviewResult<VerificationResult, FeedbackChecked>>> {
    let shared = review_context_input(
        turn.context,
        turn.context.transcript.len(),
        turn.input,
        &world_context.review_world_input,
    );
    let mut verification_tail = verification_input(
        &check.state.verification(prompts),
        check.original,
        check.state.candidate(check.original),
        check.candidate,
    );
    if !config.task_instructions.trim().is_empty() {
        verification_tail.push_str("\n\n");
        verification_tail.push_str(&crate::components::prompt::render_player_character(
            &config.task_instructions,
            &turn.context.session.player_character,
        ));
    }
    let input = CallInput::Parts(vec![
        InputPart::cached(shared),
        InputPart::text(verification_tail),
    ]);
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
    expression_tasks: Vec<crate::components::expression_tasks::policy::Decision>,
    repetition: Option<super::repetition::RepetitionAssessment>,
    repetition_finding_intro: &str,
    repetition_revision_guidance: &str,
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
        findings.push(repetition.finding(repetition_finding_intro, repetition_revision_guidance));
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
