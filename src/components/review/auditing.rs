//! Specialist input selection, typed evidence and local review rules.
use super::{
    context::{ReviewTurn, logical_authority},
    feedback::ReviewFeedback,
    protocol::checked_audit,
    requirements::{Finding, RepairRequirements, merge_findings},
};
use crate::{
    Error, Result,
    components::review::{
        client::{AuditTask, CorrectorClient, CorrectorOutput},
        inputs::{audit_input, corrector_candidate_input, corrector_shared_input},
        types::AuditResult,
    },
    domain::narrative::TurnDraft,
    inference::{
        ContextKind, LogicalContext,
        types::{CallInput, InputPart, ModelContent},
    },
    prompt_config::{AuditPrompt, CorrectorPrompt, render_player_character},
};

pub(crate) enum Evidence {
    Continuity {
        elapsed_minutes: Option<u32>,
    },
    Character {
        voice_style: Option<crate::domain::voice_monitor::Assessment>,
    },
    General,
}
pub(crate) struct Assessment {
    pub(crate) finding: Finding,
    pub(crate) evidence: Evidence,
}
impl Assessment {
    pub(crate) fn from_output(prompt: &AuditPrompt, value: &AuditResult) -> Self {
        let evidence = match prompt.task {
            AuditTask::Continuity => Evidence::Continuity {
                elapsed_minutes: value.elapsed_minutes,
            },
            AuditTask::Character => Evidence::Character {
                voice_style: value.voice_style.clone(),
            },
            AuditTask::General => Evidence::General,
        };
        Self {
            finding: Finding::from_audit(&prompt.name, value),
            evidence,
        }
    }
    pub(crate) fn elapsed_minutes(&self) -> Result<u32> {
        match self.evidence {
            Evidence::Continuity { elapsed_minutes } => elapsed_minutes.ok_or_else(|| {
                Error::InvalidModelOutput(
                    "continuity_reality audit did not return elapsed_minutes".into(),
                )
            }),
            _ => Err(Error::InvalidModelOutput(
                "missing continuity assessment".into(),
            )),
        }
    }
}
pub(crate) struct Auditing<'a, C> {
    pub(crate) client: &'a C,
    pub(crate) prompt: &'a CorrectorPrompt,
}
struct VoiceCheck<'a> {
    window: crate::domain::voice_monitor::Window,
    config: &'a crate::domain::voice_monitor::Config,
}
pub(crate) struct Candidate<'a> {
    voice: Option<VoiceCheck<'a>>,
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
impl<'a, C: CorrectorClient> Auditing<'a, C> {
    pub(crate) async fn continuity(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &ReviewFeedback<'_>,
        revised: &TurnDraft,
    ) -> Result<CorrectorOutput<AuditResult>> {
        let prompt = self.prompt.continuity()?;
        let question =
            render_player_character(&prompt.question, &scope.context.session.player_character);
        let shared = corrector_shared_input(
            scope.context,
            scope.committed_boundary,
            scope.input,
            revised,
        ) + &feedback.authority;
        let context = scope.full_snapshot(
            "audit:continuity_reality",
            self.prompt.sliding_window_turns,
            CallInput::Parts(vec![
                InputPart::cached(shared),
                InputPart::text(audit_input()),
            ]),
        );
        checked_audit(
            self.client,
            AuditTask::Continuity,
            &feedback.proposals,
            &scope.corrector_instructions,
            &question,
            &context,
        )
        .await
    }
    pub(crate) fn candidate(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &ReviewFeedback<'_>,
        draft: &TurnDraft,
    ) -> Candidate<'a> {
        Candidate::new(self.prompt, scope, &feedback.authority, draft)
    }

    pub(crate) async fn audit(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &ReviewFeedback<'_>,
        draft: &TurnDraft,
        prompt: &AuditPrompt,
        candidate: &Candidate<'_>,
    ) -> Result<CorrectorOutput<AuditResult>> {
        let request = candidate.request(self.prompt, scope, &feedback.authority, draft, prompt)?;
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
    pub(crate) fn decide(
        &self,
        scope: &ReviewTurn<'_>,
        candidate: &Candidate<'_>,
        audits: &[Assessment],
        history: Option<&super::balance::History>,
        labels: &[crate::domain::balance::Label],
    ) -> Result<LocalDecisions> {
        let mut findings = audits.iter().map(|a| a.finding.clone()).collect::<Vec<_>>();
        let mut notes = Vec::new();
        let voice = if let Some(voice) = &candidate.voice {
            let assessment = audits
                .iter()
                .find_map(|a| match &a.evidence {
                    Evidence::Character { voice_style } => voice_style.clone(),
                    _ => None,
                })
                .ok_or_else(|| {
                    Error::InvalidModelOutput(
                        "stable_character did not return required voice_style assessment".into(),
                    )
                })?;
            let decision = voice
                .window
                .decide(assessment, voice.config, &scope.boundary)?;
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
        let balance = if let (Some(config), Some(history)) = (&self.prompt.balance, history) {
            let decisions = config.suppress(
                &history.labels(),
                labels,
                &candidate.speech,
                &scope.boundary,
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
            .ok_or_else(|| Error::InvalidModelOutput("missing continuity assessment".into()))?
            .elapsed_minutes()?;
        if continuity.next().is_some() {
            return Err(Error::InvalidPromptConfig(
                "duplicate continuity assessment".into(),
            ));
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

impl<'a> Candidate<'a> {
    pub(crate) fn new(
        prompt: &'a CorrectorPrompt,
        scope: &ReviewTurn<'_>,
        authority: &str,
        draft: &TurnDraft,
    ) -> Self {
        let voice = prompt.voice_monitor.as_ref().and_then(|config| {
            crate::domain::voice_monitor::Window::new(scope.context, &draft.narrative, config)
                .map(|window| VoiceCheck { window, config })
        });
        let speech = prompt
            .balance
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
        Candidate {
            voice,
            speech,
            recognition,
            recent_shared,
        }
    }
    pub(crate) fn request(
        &self,
        corrector: &CorrectorPrompt,
        scope: &ReviewTurn<'_>,
        authority: &str,
        draft: &TurnDraft,
        prompt: &AuditPrompt,
    ) -> Result<super::requests::AuditRequest> {
        let mut question =
            render_player_character(&prompt.question, &scope.context.session.player_character);
        let mut shared = if prompt.full_context {
            corrector_shared_input(scope.context, scope.committed_boundary, scope.input, draft)
                + authority
        } else {
            self.recent_shared.clone()
        };
        if prompt.task == AuditTask::Character {
            if corrector.voice_monitor.is_some() {
                question.push_str(crate::domain::voice_monitor::INSTRUCTIONS);
            } else {
                question.push_str("\n没有 runtime 声线识别任务时 voice_style 返回 null。");
            }
            if let Some(voice) = &self.voice {
                shared.push_str(&voice.window.input()?);
            }
        }
        let history = if prompt.full_context {
            &scope.corrector_committed_history
        } else {
            &scope.recent_history
        };
        Ok(super::requests::AuditRequest {
            task: prompt.task,
            instructions: super::protocol::feedback_instructions(&scope.corrector_instructions),
            question,
            context: LogicalContext {
                input_binding: crate::inference::InputBinding::Whole,
                authority: Some(logical_authority(
                    scope.context,
                    scope.attempt_id,
                    scope.request_id,
                    &format!("audit:{}", prompt.name),
                    prompt.full_context,
                    corrector.sliding_window_turns,
                )),
                kind: ContextKind::Snapshot,
                fixed: vec![ModelContent::user_text(&scope.corrector_cache_prefix)],
                history: vec![ModelContent::user_text(history)],
                input: CallInput::Parts(vec![
                    InputPart::cached(&shared),
                    InputPart::text(audit_input()),
                ]),
            },
        })
    }
}
