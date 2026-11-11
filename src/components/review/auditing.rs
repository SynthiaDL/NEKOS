//! Typed audit evidence and aggregation of independent capability decisions.
use super::{
    client::{AuditTask, ReviewOutput},
    config::{AuditConfig, CheckedReviewConfig, SingleReviewConfig},
    feedback::ReviewWorldContext,
    protocol::{FeedbackChecked, ReviewResult, checked_audit},
    requests::{AuditInput, audit_request, continuity_request},
    requirements::{Finding, RepairRequirements, merge_findings},
    types::AuditResult,
};
use crate::Result;
use crate::components::context::TurnContext;
use crate::components::error::Error as ComponentError;
use crate::components::writing::TurnDraft;
use crate::inference::types::StructuredClient;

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

pub(crate) struct AuditExecutor<'a, R> {
    pub(crate) client: &'a R,
    pub(crate) config: &'a AuditConfig,
}
pub(crate) struct RevisionContinuity<'a, R> {
    pub(crate) client: &'a R,
    pub(crate) config: &'a SingleReviewConfig,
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
    pub(crate) fn accept_unrevised(&self, mut draft: TurnDraft) -> TurnDraft {
        draft.elapsed_minutes = self.elapsed_minutes;
        draft
    }
}
impl<R: StructuredClient> AuditExecutor<'_, R> {
    pub(crate) async fn audit(
        &self,
        turn: &TurnContext<'_>,
        world_context: &ReviewWorldContext,
        draft: &TurnDraft,
    ) -> Result<ReviewOutput<ReviewResult<AuditResult, FeedbackChecked>>> {
        let request = audit_request(
            self.config,
            AuditInput {
                context: turn.context,
                user_input: turn.input,
                draft,
                world_context_text: &world_context.review_world_input,
                attempt_id: turn.attempt_id,
                request_id: turn.request_id,
            },
        );
        checked_audit(
            self.client,
            request.task,
            world_context.proposals(),
            &request.instructions,
            &request.question,
            request.context,
        )
        .await
    }
}
impl<R: StructuredClient> RevisionContinuity<'_, R> {
    pub(crate) async fn check(
        &self,
        turn: &TurnContext<'_>,
        world_context: &ReviewWorldContext,
        draft: &TurnDraft,
    ) -> Result<ReviewOutput<ReviewResult<AuditResult, FeedbackChecked>>> {
        let request = continuity_request(
            self.config,
            AuditInput {
                context: turn.context,
                user_input: turn.input,
                draft,
                world_context_text: &world_context.review_world_input,
                attempt_id: turn.attempt_id,
                request_id: turn.request_id,
            },
        );
        checked_audit(
            self.client,
            request.task,
            world_context.proposals(),
            &request.instructions,
            &request.question,
            request.context,
        )
        .await
    }
}
/// Review combines capability decisions without owning their detection or frequency rules.
pub(crate) struct CapabilityDecisions;
impl CapabilityDecisions {
    pub(crate) fn decide(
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
            findings.push(repetition.finding());
        }
        LocalDecisions {
            repetition_present,
            findings,
            notes,
        }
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
