//! Specialist input selection, typed evidence and local review rules.
use super::protocol::{FeedbackChecked, ReviewResult};
use super::{
    context::ReviewTurn,
    feedback::ReviewFeedback,
    protocol::checked_audit,
    requirements::{Finding, RepairRequirements, merge_findings},
};
use crate::config::Error as ConfigError;
use crate::domain::Error as DomainError;
use crate::{
    Result,
    components::prompt::render_player_character,
    components::review::config::AuditConfig,
    components::review::config::ReviewConfig,
    components::review::{
        client::{AuditTask, CorrectorClient, CorrectorOutput},
        inputs::{corrector_candidate_input, corrector_shared_input},
        types::AuditResult,
    },
    domain::narrative::TurnDraft,
    inference::types::{CallInput, InputPart},
};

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
        value: &ReviewResult<AuditResult, FeedbackChecked>,
    ) -> Self {
        let evidence = match prompt.task {
            AuditTask::Continuity => Evidence::Continuity {
                elapsed_minutes: value.elapsed_minutes,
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
                DomainError::InvalidModelOutput(
                    "continuity_reality audit did not return elapsed_minutes".into(),
                )
            })?),
            _ => {
                Err(DomainError::InvalidModelOutput("missing continuity assessment".into()).into())
            }
        }
    }
}
pub(crate) struct AuditExecutor<'a, C> {
    pub(crate) client: &'a C,
    pub(crate) prompt: &'a ReviewConfig,
}
pub(crate) struct VoiceCheck<'a> {
    pub(crate) window: crate::domain::voice_monitor::Window,
    config: &'a crate::domain::voice_monitor::Config,
}
pub(crate) struct CandidateReviewInputs<'a> {
    pub(crate) voice: Option<VoiceCheck<'a>>,
    pub(crate) speech: Vec<crate::domain::balance::Speech>,
    pub(crate) recognition: crate::domain::balance::Request,
    pub(crate) recent_shared: String,
}
pub(crate) struct LocalDecisions {
    pub(crate) voice: Option<crate::domain::voice_monitor::Decision>,
    pub(crate) balance: Option<Vec<crate::domain::balance::Suppression>>,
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
impl<C: CorrectorClient> AuditExecutor<'_, C> {
    pub(crate) async fn continuity(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &ReviewFeedback<'_>,
        revised: &TurnDraft,
    ) -> Result<CorrectorOutput<ReviewResult<AuditResult, FeedbackChecked>>> {
        let prompt = &self.prompt.revision_continuity;
        let question =
            render_player_character(&prompt.question, &scope.context.session.player_character);
        let shared = corrector_shared_input(
            scope.context,
            scope.committed_history_len,
            scope.input,
            revised,
        ) + &feedback.review_world_input;
        let context = scope.snapshot(
            "revision_continuity",
            prompt.history,
            CallInput::Parts(vec![InputPart::cached(shared)]),
        );
        checked_audit(
            self.client,
            AuditTask::Continuity,
            &feedback.proposals,
            &render_player_character(
                &prompt.instructions,
                &scope.context.session.player_character,
            ),
            &question,
            &context,
        )
        .await
    }
    pub(crate) async fn audit(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &ReviewFeedback<'_>,
        draft: &TurnDraft,
        prompt: &AuditConfig,
        candidate: &CandidateReviewInputs<'_>,
    ) -> Result<CorrectorOutput<ReviewResult<AuditResult, FeedbackChecked>>> {
        let request = candidate.request(scope, &feedback.review_world_input, draft, prompt);
        checked_audit(
            self.client,
            request.task,
            &feedback.proposals,
            &request.instructions,
            &request.question,
            &request.context,
        )
        .await
    }
}
/// Client-free business adjudication.
pub(crate) struct ReviewAdjudicator<'a> {
    pub(crate) prompt: &'a ReviewConfig,
}
impl ReviewAdjudicator<'_> {
    pub(crate) fn decide(
        &self,
        scope: &ReviewTurn<'_>,
        candidate: &CandidateReviewInputs<'_>,
        audits: &[Assessment],
        history: Option<&super::balance::History>,
        labels: &[crate::domain::balance::Label],
        voice_assessment: Option<crate::domain::voice_monitor::Assessment>,
    ) -> Result<LocalDecisions> {
        let mut findings = audits.iter().map(|a| a.finding.clone()).collect::<Vec<_>>();
        let mut notes = Vec::new();
        let voice = if let Some(voice) = &candidate.voice {
            let assessment = voice_assessment.ok_or_else(|| {
                DomainError::InvalidModelOutput("missing voice recognition result".into())
            })?;
            let decision = voice
                .window
                .decide(assessment, voice.config, &scope.sampling_key)?;
            findings.push(Finding::adjustment(
                "voice_style_frequency",
                decision.requires_revision,
                decision.repair(),
            ));
            if decision.disallowed && !decision.requires_revision {
                notes.push("本轮 runtime 声线抽签已禁止香草技术腔。候选原本没有此风格；修复其他问题时也不得新引入该风格，不重新抽签。\n".into());
            }
            Some(decision)
        } else {
            None
        };
        let balance = if let (Some(config), Some(history)) = (&self.prompt.balance.policy, history)
        {
            let decisions = config.suppress(
                &history.labels(),
                labels,
                &candidate.speech,
                &scope.sampling_key,
            );
            let required = decisions.iter().any(|d| d.requires_revision);
            let repair = config.repair(&decisions);
            if required {
                findings.push(Finding::adjustment(
                    "balance_frequency",
                    true,
                    repair.unwrap_or_default(),
                ));
            } else if let Some(note) = repair {
                notes.push(note);
            }
            Some(decisions)
        } else {
            None
        };
        Ok(LocalDecisions {
            voice,
            balance,
            findings,
            notes,
        })
    }
}
impl ReviewReport {
    pub(crate) fn conclude(
        audits: &[Assessment],
        decisions: LocalDecisions,
        feedback: &mut ReviewFeedback<'_>,
    ) -> Result<ReviewReport> {
        let mut continuity = audits
            .iter()
            .filter(|a| matches!(a.evidence, Evidence::Continuity { .. }));
        let elapsed_minutes = continuity
            .next()
            .ok_or_else(|| DomainError::InvalidModelOutput("missing continuity assessment".into()))?
            .elapsed_minutes()?;
        if continuity.next().is_some() {
            return Err(ConfigError::InvalidConfiguration(
                "duplicate continuity assessment".into(),
            )
            .into());
        }
        merge_findings(&decisions.findings, feedback)?;
        Ok(ReviewReport {
            elapsed_minutes,
            repair: RepairRequirements::new(
                decisions.findings,
                decisions.notes,
                feedback.new_rejections(),
            ),
        })
    }
}

impl<'a> CandidateReviewInputs<'a> {
    pub(crate) fn new(
        prompt: &'a ReviewConfig,
        scope: &ReviewTurn<'_>,
        authority: &str,
        draft: &TurnDraft,
    ) -> Self {
        let voice = prompt.voice.monitoring.as_ref().and_then(|config| {
            crate::domain::voice_monitor::Window::new(scope.context, &draft.narrative, config)
                .map(|window| VoiceCheck { window, config })
        });
        let speech = prompt
            .balance
            .policy
            .as_ref()
            .map(|config| {
                config
                    .catalog
                    .speeches(&draft.narrative, &scope.context.session.player_character)
            })
            .unwrap_or_default();
        let recognition = crate::domain::balance::Request {
            items: speech.iter().cloned().map(|s| (None, s)).collect(),
        };
        let recent_shared =
            corrector_candidate_input(scope.context, scope.input, draft) + authority;
        CandidateReviewInputs {
            voice,
            speech,
            recognition,
            recent_shared,
        }
    }
    pub(crate) fn request(
        &self,
        scope: &ReviewTurn<'_>,
        authority: &str,
        draft: &TurnDraft,
        prompt: &AuditConfig,
    ) -> super::requests::AuditRequest {
        let question =
            render_player_character(&prompt.question, &scope.context.session.player_character);
        let shared = if prompt.history == crate::components::review::config::HistorySelection::Full
        {
            corrector_shared_input(
                scope.context,
                scope.committed_history_len,
                scope.input,
                draft,
            ) + authority
        } else {
            self.recent_shared.clone()
        };
        super::requests::AuditRequest {
            task: prompt.task,
            instructions: render_player_character(
                &prompt.instructions,
                &scope.context.session.player_character,
            ),
            question,
            context: scope.snapshot(
                &format!("audit:{}", prompt.id),
                prompt.history,
                CallInput::Parts(vec![InputPart::cached(&shared)]),
            ),
        }
    }
}
