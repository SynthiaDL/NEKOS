//! Business findings stay structured until a model request is rendered.
use super::config::ReviewPrompts;
use super::feedback::ReviewWorldContext;
use super::protocol::{FeedbackChecked, ReviewResult};
use crate::Result;
use crate::components::planning::proposals::RejectionRecord;
use crate::components::planning::proposals::Rejections;
use crate::components::planning::proposals::RejectionsChecked;
use crate::components::review::types::AuditResult;
use crate::components::review::types::VerificationResult;
use crate::components::writing::CheckedTurnDraft;
use std::fmt::Write as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RequirementScope {
    /// Must be repaired and checked during final verification.
    Required,
    /// Authorizes an adjustment; leftovers alone do not fail verification.
    AuthorizedAdjustment,
}
#[derive(Debug, Clone)]
pub(crate) struct Finding {
    pub source: String,
    pub scope: RequirementScope,
    pub requires_revision: bool,
    pub review: String,
    pub repair_guidance: Option<String>,
    pub rejections: Option<Rejections<RejectionsChecked>>,
}
impl Finding {
    pub(crate) fn from_audit(
        source: &str,
        audit: ReviewResult<AuditResult, FeedbackChecked>,
    ) -> Self {
        let (audit, rejections) = audit.into_parts();
        Self {
            source: source.into(),
            scope: RequirementScope::Required,
            requires_revision: audit.requires_revision,
            review: audit.review,
            repair_guidance: None,
            rejections: Some(rejections),
        }
    }
    pub(crate) fn adjustment(source: &str, requires_revision: bool, review: String) -> Self {
        Self {
            source: source.into(),
            scope: RequirementScope::AuthorizedAdjustment,
            requires_revision,
            review,
            repair_guidance: None,
            rejections: None,
        }
    }
    pub(crate) fn with_repair_guidance(mut self, guidance: Option<String>) -> Self {
        self.repair_guidance = guidance;
        self
    }
}

#[derive(Debug, Clone)]
pub(crate) struct RepairRequirements {
    findings: Vec<Finding>,
    notes: Vec<String>,
    rejections: Vec<RejectionRecord>,
}
impl RepairRequirements {
    pub(crate) fn new(
        findings: Vec<Finding>,
        notes: Vec<String>,
        rejections: &[RejectionRecord],
    ) -> Option<Self> {
        findings.iter().any(|f| f.requires_revision).then(|| Self {
            findings,
            notes,
            rejections: rejections.to_vec(),
        })
    }
    pub(crate) fn repair(&self, prompts: &ReviewPrompts) -> String {
        let mut text = render_findings(self.findings.iter(), prompts);
        for note in &self.notes {
            text.push('\n');
            text.push_str(note);
        }
        text.push_str(&rejection_requirements(&self.rejections, prompts));
        for guidance in self
            .findings
            .iter()
            .filter(|f| f.requires_revision)
            .filter_map(|f| f.repair_guidance.as_deref())
            .filter(|g| !g.trim().is_empty())
        {
            text.push_str("\n\n");
            text.push_str(guidance.trim());
        }
        text
    }
    pub(crate) fn verification(&self, prompts: &ReviewPrompts) -> String {
        let hard: Vec<_> = self
            .findings
            .iter()
            .filter(|f| f.scope == RequirementScope::Required)
            .collect();
        let mut text = if hard.iter().any(|f| f.requires_revision) {
            render_findings(hard.into_iter(), prompts)
        } else {
            format!("{}\n", prompts.no_hard_requirements)
        };
        let soft: Vec<_> = self
            .findings
            .iter()
            .filter(|f| f.scope == RequirementScope::AuthorizedAdjustment && f.requires_revision)
            .collect();
        if !soft.is_empty() {
            let _ = write!(
                text,
                "\n## 已授权的软调整（不作落实检查）\n\n{}\n",
                prompts.soft_adjustments_intro
            );
            for finding in soft {
                let _ = write!(
                    text,
                    "\n### [{}]\n\n{}\n",
                    finding.source,
                    finding.review.trim()
                );
            }
        }
        text.push_str(&rejection_requirements(&self.rejections, prompts));
        text
    }
}
fn render_findings<'a>(
    findings: impl Iterator<Item = &'a Finding>,
    prompts: &ReviewPrompts,
) -> String {
    let mut text = format!("{}\n", prompts.findings_intro);
    for finding in findings.filter(|f| f.requires_revision) {
        let _ = write!(
            text,
            "\n## [{}]\n\n{}\n",
            finding.source,
            finding.review.trim()
        );
    }
    text
}
fn rejection_requirements(records: &[RejectionRecord], prompts: &ReviewPrompts) -> String {
    if records.is_empty() {
        return String::new();
    }
    format!(
        "\n{}\n{}",
        prompts.rejection_requirements_intro,
        serde_json::to_string(
            &crate::components::planning::proposals::review_feedback_input(records)
        )
        .expect("feedback is serializable")
    )
}

pub(crate) struct RevisionState {
    requirements: RepairRequirements,
    review: Option<String>,
    candidate: Option<CheckedTurnDraft>,
}
pub(crate) enum RevisionDecision {
    Accepted(CheckedTurnDraft),
    Rejected {
        source: &'static str,
        review: String,
        candidate: CheckedTurnDraft,
    },
}
impl RevisionState {
    pub(crate) fn new(requirements: RepairRequirements) -> Self {
        Self {
            requirements,
            review: None,
            candidate: None,
        }
    }
    pub(crate) fn candidate<'a>(
        &'a self,
        original: &'a CheckedTurnDraft,
    ) -> &'a CheckedTurnDraft {
        self.candidate.as_ref().unwrap_or(original)
    }
    pub(crate) fn repair(&self, prompts: &ReviewPrompts) -> String {
        self.with_feedback(self.requirements.repair(prompts), prompts)
    }
    pub(crate) fn verification(&self, prompts: &ReviewPrompts) -> String {
        self.with_feedback(self.requirements.verification(prompts), prompts)
    }
    fn with_feedback(&self, original: String, prompts: &ReviewPrompts) -> String {
        match &self.review {
            Some(review) => crate::components::review::inputs::verification_repair_instructions(
                &original, review, prompts,
            ),
            None => original,
        }
    }
    pub(crate) fn retry(&mut self, candidate: CheckedTurnDraft, review: String) {
        self.candidate = Some(candidate);
        self.review = Some(review);
    }
    pub(crate) fn assess(
        &mut self,
        revised: CheckedTurnDraft,
        verification: ReviewResult<VerificationResult, FeedbackChecked>,
        continuity: super::auditing::Assessment,
        world_context: &mut ReviewWorldContext,
    ) -> Result<RevisionDecision> {
        let old_count = world_context.rejections().len();
        let (verification, rejections) = verification.into_parts();
        world_context.merge("verification", &rejections)?;
        if let Some(rejections) = &continuity.finding.rejections {
            world_context.merge("revision_continuity", rejections)?;
        }
        world_context.refresh()?;
        self.requirements
            .rejections
            .extend_from_slice(&world_context.rejections()[old_count..]);
        if verification.passed && !continuity.finding.requires_revision {
            let revised = revised.with_elapsed_minutes(continuity.elapsed_minutes()?);
            return Ok(RevisionDecision::Accepted(revised));
        }
        let (source, review) = match (!verification.passed, continuity.finding.requires_revision) {
            (true, true) => (
                "review verification and revised continuity audit",
                format!(
                    "### [终验]\n\n{}\n\n### [返修连续性]\n\n{}",
                    verification.review.trim(),
                    continuity.finding.review.trim()
                ),
            ),
            (true, false) => ("review verification", verification.review),
            (false, true) => ("revised continuity audit", continuity.finding.review),
            (false, false) => unreachable!(),
        };
        Ok(RevisionDecision::Rejected {
            source,
            review,
            candidate: revised,
        })
    }
}

pub(crate) fn merge_findings(
    findings: &[Finding],
    world_context: &mut ReviewWorldContext,
) -> Result<()> {
    for finding in findings {
        if let Some(rejections) = &finding.rejections {
            world_context.merge(&finding.source, rejections)?;
        }
    }
    world_context.refresh()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::review::auditing::{Assessment, Evidence};
    fn finding(source: &str, scope: RequirementScope, review: &str) -> Finding {
        Finding {
            source: source.into(),
            scope,
            requires_revision: true,
            review: review.into(),
            repair_guidance: None,
            rejections: None,
        }
    }
    #[test]
    fn scope_survives_renaming_and_names_cannot_grant_soft_exemption() {
        let prompts = super::super::config::file::tracked_prompts();
        let requirements = RepairRequirements::new(
            vec![
                finding(
                    "expression_style_frequency",
                    RequirementScope::Required,
                    "repair the fact",
                ),
                finding(
                    "renamed_arbitrary_label",
                    RequirementScope::AuthorizedAdjustment,
                    "adjust expression",
                ),
            ],
            vec![],
            &[],
        )
        .unwrap();
        let rendered = requirements.verification(&prompts);
        let (required, authorized) = rendered.split_once("## 已授权的软调整").unwrap();
        assert!(required.contains("repair the fact"));
        assert!(!required.contains("adjust expression"));
        assert!(authorized.contains("adjust expression"));
        assert!(requirements.repair(&prompts).contains("repair the fact"));
        assert!(requirements.repair(&prompts).contains("adjust expression"));
    }
    #[test]
    fn retry_preserves_original_targets_and_separate_verification_scope() {
        let prompts = super::super::config::file::tracked_prompts();
        let requirements = RepairRequirements::new(
            vec![
                finding("hard", RequirementScope::Required, "original fact"),
                finding(
                    "soft",
                    RequirementScope::AuthorizedAdjustment,
                    "authorized expression",
                ),
            ],
            vec!["do not redraw".into()],
            &[],
        )
        .unwrap();
        let candidate = crate::components::writing::TurnDraft::new(99, "candidate".into())
            .check("player")
            .unwrap();
        let mut state = RevisionState::new(requirements);
        state.retry(candidate, "first failure".into());
        assert!(state.repair(&prompts).contains("original fact"));
        assert!(state.repair(&prompts).contains("do not redraw"));
        assert!(state.repair(&prompts).contains("first failure"));
        assert!(state.verification(&prompts).contains("已授权的软调整"));
        let next = crate::components::writing::TurnDraft::new(100, "next".into())
            .check("player")
            .unwrap();
        state.retry(next, "latest failure".into());
        assert!(state.repair(&prompts).contains("original fact"));
        assert!(state.repair(&prompts).contains("latest failure"));
        assert!(!state.repair(&prompts).contains("first failure"));
    }
    #[test]
    fn domain_acceptance_requires_both_checks_and_uses_continuity_time() {
        let prompts = super::super::config::file::tracked_prompts();
        for (verified, continuous) in [(true, true), (false, true), (true, false), (false, false)] {
            let candidate = crate::components::writing::TurnDraft::new(99, "candidate".into())
                .check("player")
                .unwrap();
            let requirements = RepairRequirements::new(
                vec![finding("audit", RequirementScope::Required, "repair")],
                vec![],
                &[],
            )
            .unwrap();
            let mut state = RevisionState::new(requirements);
            let mut continuity_finding = finding(
                "renamed continuity",
                RequirementScope::Required,
                "continuity defect",
            );
            continuity_finding.requires_revision = !continuous;
            let continuity = Assessment {
                finding: continuity_finding,
                evidence: Evidence::Continuity { elapsed_minutes: 7 },
            };
            let mut world_context = ReviewWorldContext::new(
                None,
                1,
                "draft-boundary".into(),
                "revision-boundary".into(),
                prompts.clone(),
            )
            .unwrap();
            let decision = state
                .assess(
                    candidate,
                    ReviewResult::<VerificationResult>::new(VerificationResult {
                        proposal_rejections: vec![],
                        passed: verified,
                        review: "verification defect".into(),
                    })
                    .check(world_context.proposals())
                    .unwrap(),
                    continuity,
                    &mut world_context,
                )
                .unwrap();
            match decision {
                RevisionDecision::Accepted(draft) => {
                    assert!(verified && continuous);
                    assert_eq!(draft.elapsed_minutes, 7);
                }
                RevisionDecision::Rejected {
                    source,
                    review,
                    candidate,
                } => {
                    assert!(!verified || !continuous);
                    if !verified && !continuous {
                        assert_eq!(source, "review verification and revised continuity audit");
                        assert!(review.contains("verification defect"));
                        assert!(review.contains("continuity defect"));
                        state.retry(candidate, review);
                        assert!(state.repair(&prompts).contains("verification defect"));
                        assert!(state.repair(&prompts).contains("continuity defect"));
                    }
                }
            }
        }
    }
}
