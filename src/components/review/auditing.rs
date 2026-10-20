//! Specialist input selection, typed evidence and local review rules.
use super::{
    context::{ReviewTurn, logical_authority},
    feedback::ReviewFeedback,
    protocol::checked_audit,
    requirements::{Finding, RepairRequirements, merge_findings},
};
use crate::{
    Error, Result,
    inference::{ContextKind, LogicalContext},
    llm::{CallInput, InputPart, ModelContent},
    model_input::{audit_input, corrector_candidate_input, corrector_shared_input},
    prompt_config::{AuditPrompt, CorrectorPrompt, render_player_character},
    role_client::{AuditTask, CorrectorClient, CorrectorOutput},
    runtime_types::{AuditResult, TurnDraft},
};

pub(crate) enum Evidence {
    Continuity {
        elapsed_minutes: Option<u32>,
    },
    Character {
        voice_style: Option<crate::voice_monitor::Assessment>,
    },
    General,
}
pub(crate) struct Assessment {
    pub(crate) finding: Finding,
    pub(crate) evidence: Evidence,
}
impl Assessment {
    pub(crate) fn from_output(prompt: &AuditPrompt, value: &AuditResult) -> Result<Self> {
        let evidence = match prompt.task {
            AuditTask::Continuity => Evidence::Continuity {
                elapsed_minutes: value.elapsed_minutes,
            },
            AuditTask::Character => Evidence::Character {
                voice_style: value.voice_style.clone(),
            },
            AuditTask::General | AuditTask::Generic => Evidence::General,
            AuditTask::Balance => {
                return Err(Error::InvalidPromptConfig(
                    "balance recognition is not a specialist audit".into(),
                ));
            }
        };
        Ok(Self {
            finding: Finding::from_audit(&prompt.name, value),
            evidence,
        })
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
pub(crate) struct Candidate {
    pub(crate) voice_window: Option<crate::voice_monitor::Window>,
    pub(crate) speech: Vec<crate::balance::Speech>,
    pub(crate) recognition: crate::balance::Request,
    pub(crate) recent_shared: String,
}
pub(crate) struct LocalDecisions {
    pub(crate) voice: Option<crate::voice_monitor::Decision>,
    pub(crate) balance: Option<Vec<crate::balance::Suppression>>,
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
impl<C: CorrectorClient> Auditing<'_, C> {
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
    ) -> Candidate {
        let voice_window = self.prompt.voice_monitor.as_ref().and_then(|config| {
            crate::voice_monitor::Window::new(scope.context, &draft.narrative, config)
        });
        let speech = self
            .prompt
            .balance
            .as_ref()
            .map(|config| {
                config
                    .catalog
                    .speeches(&draft.narrative, &scope.context.session.player_character)
            })
            .unwrap_or_default();
        let recognition = crate::balance::Request {
            items: speech.iter().cloned().map(|s| (None, s)).collect(),
        };
        let recent_shared =
            corrector_candidate_input(scope.context, scope.input, draft) + &feedback.authority;
        Candidate {
            voice_window,
            speech,
            recognition,
            recent_shared,
        }
    }
    pub(crate) async fn audit(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &ReviewFeedback<'_>,
        draft: &TurnDraft,
        prompt: &AuditPrompt,
        candidate: &Candidate,
    ) -> Result<CorrectorOutput<AuditResult>> {
        let mut question =
            render_player_character(&prompt.question, &scope.context.session.player_character);
        let mut shared = if prompt.full_context {
            corrector_shared_input(scope.context, scope.committed_boundary, scope.input, draft)
                + &feedback.authority
        } else {
            candidate.recent_shared.clone()
        };
        if prompt.task == AuditTask::Character {
            if self.prompt.voice_monitor.is_some() {
                question.push_str(crate::voice_monitor::INSTRUCTIONS);
            } else {
                question.push_str("\n没有 runtime 声线识别任务时 voice_style 返回 null。");
            }
            if let Some(window) = &candidate.voice_window {
                shared.push_str(&window.input()?);
            }
        }
        let history = if prompt.full_context {
            &scope.corrector_committed_history
        } else {
            &scope.recent_history
        };
        checked_audit(
            self.client,
            prompt.task,
            &feedback.proposals,
            &scope.corrector_instructions,
            &question,
            &LogicalContext {
                input_binding: crate::inference::InputBinding::Whole,
                authority: Some(logical_authority(
                    scope.context,
                    scope.attempt_id,
                    scope.request_id,
                    &format!("audit:{}", prompt.name),
                    prompt.full_context,
                    self.prompt.sliding_window_turns,
                )),
                kind: ContextKind::Snapshot,
                fixed: vec![ModelContent::user_text(&scope.corrector_cache_prefix)],
                history: vec![ModelContent::user_text(history)],
                input: CallInput::Parts(vec![
                    InputPart::cached(&shared),
                    InputPart::text(audit_input()),
                ]),
            },
        )
        .await
    }
    pub(crate) fn decide(
        &self,
        scope: &ReviewTurn<'_>,
        candidate: &Candidate,
        audits: &[Assessment],
        history: Option<&super::balance::History>,
        labels: &[crate::balance::Label],
    ) -> Result<LocalDecisions> {
        let mut findings = audits.iter().map(|a| a.finding.clone()).collect::<Vec<_>>();
        let mut notes = Vec::new();
        let voice = if let Some(window) = &candidate.voice_window {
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
            let decision = window.decide(
                assessment,
                self.prompt.voice_monitor.as_ref().ok_or_else(|| {
                    Error::InvalidPromptConfig("missing voice monitor configuration".into())
                })?,
                &scope.boundary,
            )?;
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
