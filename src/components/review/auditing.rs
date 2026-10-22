//! Typed audit evidence and aggregation of independent capability decisions.
use super::{
    client::{AuditFormat, AuditTask, CorrectorOutput},
    config::AuditConfig,
    feedback::ReviewFeedback,
    protocol::{FeedbackChecked, ReviewResult, checked_audit},
    requests::{AuditInput, audit_request, continuity_request},
    requirements::{Finding, RepairRequirements, merge_findings},
    types::AuditResult,
};
use crate::Result;
use crate::components::context::TurnContext;
use crate::components::error::Error as ComponentError;
use crate::components::writing::TurnDraft;
use crate::config::Error as ConfigError;
use crate::inference::types::StructuredClient;
pub(crate) enum Evidence {
    Continuity { elapsed_minutes: Option<u32> },
    Character,
    General,
}
pub(crate) struct Assessment {
    pub(crate) finding: Finding,
    pub(crate) evidence: Evidence,
}
impl Assessment {
    pub(crate) fn from_output(
        prompt: &AuditConfig,
        value: ReviewResult<AuditResult, FeedbackChecked>,
    ) -> Self {
        let evidence = match prompt.task {
            AuditTask::Continuity => Evidence::Continuity {
                elapsed_minutes: value.value().elapsed_minutes,
            },
            AuditTask::Character => Evidence::Character,
            AuditTask::General => Evidence::General,
        };
        Self {
            finding: Finding::from_audit(prompt.id.as_str(), value),
            evidence,
        }
    }
    pub(crate) fn elapsed_minutes(&self) -> Result<u32> {
        match self.evidence {
            Evidence::Continuity { elapsed_minutes } => Ok(elapsed_minutes.ok_or_else(|| {
                ComponentError::InvalidModelOutput(
                    "continuity_reality audit did not return elapsed_minutes".into(),
                )
            })?),
            _ => Err(
                ComponentError::InvalidModelOutput("missing continuity assessment".into()).into(),
            ),
        }
    }
}
pub(crate) struct AuditExecutor<'a, C> {
    pub(crate) client: &'a C,
    pub(crate) format: AuditFormat,
    pub(crate) prompt: &'a AuditConfig,
}
pub(crate) struct LocalDecisions {
    pub(crate) voice: Option<crate::components::voice::policy::Decision>,
    pub(crate) balance: Option<Vec<crate::components::balance::policy::Suppression>>,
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
impl<C: StructuredClient> AuditExecutor<'_, C> {
    pub(crate) async fn audit(
        &self,
        turn: &TurnContext<'_>,
        feedback: &ReviewFeedback,
        draft: &TurnDraft,
    ) -> Result<CorrectorOutput<ReviewResult<AuditResult, FeedbackChecked>>> {
        self.execute(turn, feedback, draft, false).await
    }
    pub(crate) async fn continuity(
        &self,
        turn: &TurnContext<'_>,
        feedback: &ReviewFeedback,
        draft: &TurnDraft,
    ) -> Result<CorrectorOutput<ReviewResult<AuditResult, FeedbackChecked>>> {
        self.execute(turn, feedback, draft, true).await
    }
    async fn execute(
        &self,
        turn: &TurnContext<'_>,
        feedback: &ReviewFeedback,
        draft: &TurnDraft,
        continuity: bool,
    ) -> Result<CorrectorOutput<ReviewResult<AuditResult, FeedbackChecked>>> {
        let input = AuditInput {
            context: turn.context,
            user_input: turn.input,
            draft,
            world_context_text: &feedback.review_world_input,
            attempt_id: turn.attempt_id,
            request_id: turn.request_id,
        };
        let request = if continuity {
            continuity_request(self.prompt, input)
        } else {
            audit_request(self.prompt, input)
        };
        checked_audit(
            self.client,
            self.format,
            request.task,
            feedback.proposals(),
            &request.instructions,
            &request.question,
            request.context,
        )
        .await
    }
}
/// Review combines capability decisions without owning their detection or frequency rules.
pub(crate) struct ReviewAdjudicator;
impl ReviewAdjudicator {
    pub(crate) fn decide(
        voice: Option<crate::components::voice::Decision>,
        balance: Option<crate::components::balance::Decision>,
    ) -> LocalDecisions {
        let mut findings = Vec::new();
        let mut notes = Vec::new();
        let voice = voice.map(|v| {
            findings.push(Finding::adjustment(
                "voice_style_frequency",
                v.decision.requires_revision,
                v.decision.repair(),
            ));
            if let Some(note) = v.preservation_note {
                notes.push(note);
            }
            v.decision
        });
        let balance = balance.map(|b| {
            if b.requires_revision {
                findings.push(Finding::adjustment(
                    "balance_frequency",
                    true,
                    b.repair.unwrap_or_default(),
                ));
            } else if let Some(note) = b.repair {
                notes.push(note);
            }
            b.suppressions
        });
        LocalDecisions {
            voice,
            balance,
            findings,
            notes,
        }
    }
}
impl ReviewReport {
    pub(crate) fn conclude(
        audits: Vec<Assessment>,
        mut decisions: LocalDecisions,
        feedback: &mut ReviewFeedback,
    ) -> Result<ReviewReport> {
        let mut continuity = audits
            .iter()
            .filter(|a| matches!(a.evidence, Evidence::Continuity { .. }));
        let elapsed_minutes = continuity
            .next()
            .ok_or_else(|| {
                ComponentError::InvalidModelOutput("missing continuity assessment".into())
            })?
            .elapsed_minutes()?;
        if continuity.next().is_some() {
            return Err(ConfigError::InvalidConfiguration(
                "duplicate continuity assessment".into(),
            )
            .into());
        }
        let mut findings = audits.into_iter().map(|a| a.finding).collect::<Vec<_>>();
        findings.append(&mut decisions.findings);
        merge_findings(&findings, feedback)?;
        Ok(ReviewReport {
            elapsed_minutes,
            repair: RepairRequirements::new(findings, decisions.notes, feedback.new_rejections()),
        })
    }
}
