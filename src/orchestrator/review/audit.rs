//! Concurrent specialist audits and local frequency decisions.
use super::{
    AttemptTrace, AuditResult, BALANCE_AUDIT, CallInput, ContextDraft, ContextKind,
    CorrectorClient, CorrectorOutput, Drafted, Error, InputPart, LogicalContext, ModelContent,
    ModelMetrics, RepairRequirements, Result, ReviewFeedback, ReviewPipeline, ReviewTurn,
    WriterClient, audit_input, checked_audit, corrector_candidate_input, corrector_shared_input,
    elapsed_ms, logical_authority, rejection_requirements, render_player_character,
    repair_instructions, verification_scope,
};
use futures::{StreamExt, stream::FuturesUnordered};
use std::time::Instant;
pub(super) struct Audited {
    pub(super) elapsed_minutes: u32,
    pub(super) repair: Option<RepairRequirements>,
    pub(super) candidate_labels: Vec<crate::balance::Label>,
}
struct CandidateAudits {
    outputs: Vec<CorrectorOutput<AuditResult>>,
    wall_ms: u64,
    labels: Vec<crate::balance::Label>,
    speech: Vec<crate::balance::Speech>,
    voice_window: Option<crate::voice_monitor::Window>,
}
impl<W: WriterClient, C: CorrectorClient> ReviewPipeline<'_, W, C> {
    pub(super) async fn audit_draft(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &mut ReviewFeedback<'_>,
        draft: &Drafted,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Audited> {
        let CandidateAudits {
            outputs: audit_outputs,
            wall_ms: parallel_wall_ms,
            labels: candidate_labels,
            speech: candidate_speech,
            voice_window,
        } = self
            .collect_draft_audits(scope, feedback, draft, trace)
            .await?;
        let attempt_id = scope.attempt_id;
        let balance_history = &draft.balance_history;
        let voice_decision = self
            .decide_voice(scope, voice_window.as_ref(), &audit_outputs, trace)
            .await?;
        let voice_audit = voice_decision.as_ref().map(|d| AuditResult {
            proposal_rejections: Vec::new(),
            requires_revision: d.requires_revision,
            review: d.repair(),
            elapsed_minutes: None,
            voice_style: None,
            balance: None,
        });
        let mut audits = self
            .prompts
            .corrector
            .audits
            .iter()
            .zip(audit_outputs.iter())
            .map(|(prompt, output)| (prompt.name.as_str(), &output.value))
            .collect::<Vec<_>>();
        if let Some(audit) = &voice_audit {
            audits.push(("voice_style_frequency", audit));
        }
        let (balance_audit, balance_note) = self
            .decide_balance(
                scope,
                balance_history.as_ref(),
                &candidate_labels,
                &candidate_speech,
                trace,
            )
            .await?;
        if let Some(audit) = &balance_audit {
            audits.push((BALANCE_AUDIT, audit));
        }
        let audited_elapsed_minutes = audits
            .first()
            .and_then(|(_, audit)| audit.elapsed_minutes)
            .ok_or_else(|| {
                Error::InvalidModelOutput(
                    "continuity_reality audit did not return elapsed_minutes".into(),
                )
            })?;
        for (source, audit) in &audits {
            crate::proposal_feedback::validate(
                &audit.proposal_rejections,
                &feedback.proposals,
                audit.requires_revision,
            )?;
            feedback.merge(source, &audit.proposal_rejections)?;
        }
        feedback.refresh()?;
        let needs_revision = audits.iter().any(|(_, audit)| audit.requires_revision);
        let revision_names = audits
            .iter()
            .filter_map(|(name, audit)| audit.requires_revision.then_some(*name))
            .collect::<Vec<_>>();
        tracing::info!(
            attempt_id = %attempt_id,
            parallel_wall_ms,
            audited_elapsed_minutes,
            needs_revision,
            revisions = ?revision_names,
            "corrector audits completed"
        );
        let repair = initial_repair(
            &audits,
            voice_decision.as_ref(),
            balance_note.as_deref(),
            feedback.new_rejections(),
        );
        Ok(Audited {
            elapsed_minutes: audited_elapsed_minutes,
            repair,
            candidate_labels,
        })
    }

    async fn collect_draft_audits(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &ReviewFeedback<'_>,
        draft: &Drafted,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<CandidateAudits> {
        let context = scope.context;
        let input = scope.input;
        let request_id = scope.request_id;
        let committed_boundary = scope.committed_boundary;
        let corrector_instructions = &scope.corrector_instructions;
        let corrector_cache_prefix = &scope.corrector_cache_prefix;
        let corrector_committed_history = &scope.corrector_committed_history;
        let recent_history = &scope.recent_history;
        let player = &context.session.player_character;
        let draft_output = &draft.output;
        let balance = self.prompts.corrector.balance.as_ref();
        let recognizer = scope.recognizer(self.prompts.corrector.sliding_window_turns);
        let full_shared =
            corrector_shared_input(context, committed_boundary, input, &draft_output.value)
                + &feedback.authority;
        let recent_shared =
            corrector_candidate_input(context, input, &draft_output.value) + &feedback.authority;
        let voice_window = self.prompts.corrector.voice_monitor.as_ref().and_then(|c| {
            crate::voice_monitor::Window::new(context, &draft_output.value.narrative, c)
        });
        let candidate_speech = balance
            .map(|c| c.catalog.speeches(&draft_output.value.narrative, player))
            .unwrap_or_default();
        let candidate_request = crate::balance::Request {
            items: candidate_speech
                .iter()
                .cloned()
                .map(|s| (None, s))
                .collect(),
        };
        let candidate_recognition = async {
            match balance {
                Some(config) if !candidate_request.is_empty() => self
                    .recognize(&recognizer, config, &recent_shared, &candidate_request)
                    .await
                    .map(Some),
                _ => Ok(None),
            }
        };
        let (audits_result, candidate_recognition) = futures::join!(
            self.run_audits(
                context,
                corrector_instructions,
                request_id,
                corrector_cache_prefix,
                corrector_committed_history,
                recent_history,
                &full_shared,
                &recent_shared,
                voice_window.as_ref(),
                &feedback.proposals,
                trace,
            ),
            candidate_recognition
        );
        if let Ok(Some((output, _, _))) = &candidate_recognition {
            trace
                .record_model_stage(
                    "balance_recognition",
                    self.corrector.backend_name(),
                    self.corrector.model_name(),
                    output,
                )
                .await?;
        }
        let (audit_outputs, parallel_wall_ms) = audits_result?;
        let candidate_labels =
            candidate_recognition?.map_or_else(Vec::new, |(_, _, labels)| labels);
        Ok(CandidateAudits {
            outputs: audit_outputs,
            wall_ms: parallel_wall_ms,
            labels: candidate_labels,
            speech: candidate_speech,
            voice_window,
        })
    }

    async fn decide_voice(
        &self,
        scope: &ReviewTurn<'_>,
        voice_window: Option<&crate::voice_monitor::Window>,
        audit_outputs: &[CorrectorOutput<AuditResult>],
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Option<crate::voice_monitor::Decision>> {
        let boundary = &scope.boundary;
        Ok(if let Some(window) = voice_window {
            let assessment = self
                .prompts
                .corrector
                .audits
                .iter()
                .zip(audit_outputs.iter())
                .find(|(p, _)| p.name == "stable_character")
                .and_then(|(_, o)| o.value.voice_style.clone())
                .ok_or_else(|| {
                    Error::InvalidModelOutput(
                        "stable_character did not return required voice_style assessment".into(),
                    )
                })?;
            let decision = window.decide(
                assessment,
                self.prompts.corrector.voice_monitor.as_ref().unwrap(),
                boundary,
            )?;
            trace
                .record_stage(
                    "voice_style_decision",
                    "local",
                    "recency_probability_rng",
                    &serde_json::to_string(&decision)?,
                    ModelMetrics::default(),
                )
                .await?;
            Some(decision)
        } else {
            None
        })
    }

    async fn decide_balance(
        &self,
        scope: &ReviewTurn<'_>,
        balance_history: Option<&crate::orchestrator::balance::History>,
        candidate_labels: &[crate::balance::Label],
        candidate_speech: &[crate::balance::Speech],
        trace: &mut AttemptTrace<'_>,
    ) -> Result<(Option<AuditResult>, Option<String>)> {
        let boundary = &scope.boundary;
        let mut balance_note = None;
        let balance_audit = if let (Some(config), Some(history)) =
            (self.prompts.corrector.balance.as_ref(), balance_history)
        {
            let decisions = config.suppress(
                &history.labels(),
                candidate_labels,
                candidate_speech,
                boundary,
            );
            trace
                .record_stage(
                    "balance_decision",
                    "local",
                    "window_probability_rng",
                    &serde_json::to_string(&serde_json::json!({
                        "labels": candidate_labels, "suppressions": decisions
                    }))?,
                    ModelMetrics::default(),
                )
                .await?;
            let required = decisions.iter().any(|d| d.requires_revision);
            let repair = config.repair(&decisions);
            if !required {
                balance_note.clone_from(&repair);
            }
            required.then(|| AuditResult {
                proposal_rejections: Vec::new(),
                requires_revision: true,
                review: repair.unwrap_or_default(),
                elapsed_minutes: None,
                voice_style: None,
                balance: None,
            })
        } else {
            None
        };
        Ok((balance_audit, balance_note))
    }
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    async fn run_audits(
        &self,
        context: &ContextDraft,
        corrector_instructions: &str,
        request_id: &str,

        cache_prefix: &str,
        selected_full_history: &str,
        recent_history: &str,
        full_shared: &str,
        recent_shared: &str,
        voice_window: Option<&crate::voice_monitor::Window>,
        proposals: &[crate::proposal_feedback::Proposal],
        trace: &mut AttemptTrace<'_>,
    ) -> Result<(Vec<CorrectorOutput<AuditResult>>, u64)> {
        let attempt_id = trace.attempt_id();
        let started_at = Instant::now();
        let voice_input = voice_window
            .map(crate::voice_monitor::Window::input)
            .transpose()?;
        let requests = self
            .prompts
            .corrector
            .audits
            .iter()
            .enumerate()
            .map(|(index, prompt)| {
                let mut question =
                    render_player_character(&prompt.question, &context.session.player_character);
                if prompt.name == "stable_character" {
                    if self.prompts.corrector.voice_monitor.is_some() {
                        question.push_str(crate::voice_monitor::INSTRUCTIONS);
                    } else {
                        question.push_str("\n没有 runtime 声线识别任务时 voice_style 返回 null。");
                    }
                }
                let history = if prompt.full_context {
                    selected_full_history
                } else {
                    recent_history
                };
                let shared = if prompt.full_context {
                    full_shared
                } else {
                    recent_shared
                };
                let shared = if prompt.name == "stable_character" {
                    format!("{shared}{}", voice_input.as_deref().unwrap_or(""))
                } else {
                    shared.to_owned()
                };
                let input = audit_input();
                async move {
                    tracing::info!(attempt_id, audit=%prompt.name,"corrector audit started");
                    let result = checked_audit(
                        self.corrector,
                        proposals,
                        corrector_instructions,
                        &question,
                        &LogicalContext {
                            input_binding: crate::inference::InputBinding::Whole,
                            authority: Some(logical_authority(
                                context,
                                attempt_id,
                                request_id,
                                &format!("audit:{}", prompt.name),
                                prompt.full_context,
                                self.prompts.corrector.sliding_window_turns,
                            )),
                            kind: ContextKind::Snapshot,
                            fixed: vec![ModelContent::user_text(cache_prefix)],
                            history: vec![ModelContent::user_text(history)],
                            input: CallInput::Parts(vec![
                                InputPart::cached(&shared),
                                InputPart::text(input),
                            ]),
                        },
                    )
                    .await;
                    (index, result)
                }
            });
        let mut results: FuturesUnordered<_> = requests.collect();
        let mut outputs = Vec::with_capacity(self.prompts.corrector.audits.len());
        let mut first_error = None;
        while let Some((index, result)) = results.next().await {
            match result {
                Ok(audit) => {
                    let name = &self.prompts.corrector.audits[index].name;
                    trace
                        .record_model_stage(
                            &format!("audit_{name}"),
                            self.corrector.backend_name(),
                            self.corrector.model_name(),
                            &audit,
                        )
                        .await?;

                    tracing::info!(attempt_id = %attempt_id, audit = %name,
                        duration_ms = audit.metrics.duration_ms,
                        requires_revision = audit.value.requires_revision,
                        "corrector audit completed");
                    outputs.push((index, audit));
                }
                Err(error) => {
                    let name = &self.prompts.corrector.audits[index].name;
                    tracing::error!(attempt_id,audit=%name,%error,"corrector audit failed");
                    trace
                        .record_stage(
                            &format!("audit_{name}_error"),
                            self.corrector.backend_name(),
                            self.corrector.model_name(),
                            &error.to_string(),
                            ModelMetrics::default(),
                        )
                        .await?;
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        outputs.sort_by_key(|(index, _)| *index);
        Ok((
            outputs.into_iter().map(|(_, audit)| audit).collect(),
            elapsed_ms(started_at),
        ))
    }
}

fn initial_repair(
    audits: &[(&str, &AuditResult)],
    voice_decision: Option<&crate::voice_monitor::Decision>,
    balance_note: Option<&str>,
    rejections: &[crate::proposal_feedback::RejectionRecord],
) -> Option<RepairRequirements> {
    if audits.iter().any(|(_, a)| a.requires_revision) {
        let mut original_repair = repair_instructions(audits);
        if let Some(decision) = voice_decision
            && decision.disallowed
            && !decision.requires_revision
        {
            original_repair.push_str("\n本轮 runtime 声线抽签已禁止香草技术腔。候选原本没有此风格；修复其他问题时也不得新引入该风格，不重新抽签。\n");
        }
        if let Some(note) = balance_note {
            original_repair.push('\n');
            original_repair.push_str(note);
        }
        // Final verification checks consistency repairs only; effect-class suppressions are
        // soft: a leftover line never fails verification or forces another round.
        let mut original_hard = verification_scope(audits);
        let requirements = rejection_requirements(rejections);
        original_repair.push_str(&requirements);
        original_hard.push_str(&requirements);
        Some(RepairRequirements {
            repair: original_repair,
            hard: original_hard,
        })
    } else {
        None
    }
}
