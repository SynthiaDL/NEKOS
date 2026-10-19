//! Writer drafts, concurrent specialist audits, revisions and final verification.
use crate::Error;
use crate::Result;
use crate::inference::{Authority, ContextKind, LogicalContext};
use crate::llm::{CallInput, InputPart};
use crate::llm::{ModelContent, ModelMetrics};
use crate::model_input::{
    anchored_transcript_input, audit_input, context_cache_prefix, corrector_candidate_input,
    corrector_context_input, corrector_shared_input, recent_transcript_input, repair_instructions,
    verification_input, verification_repair_instructions, writer_context_cache_prefix,
    writer_revision_input, writer_tail,
};
use crate::prompt_config::{PromptConfig, render_player_character};
use crate::role_client::{CorrectorClient, CorrectorOutput, WriterClient, WriterOutput};
use crate::runtime_types::{AuditResult, ContextDraft};
use crate::storage::Storage;
use futures::{StreamExt, stream::FuturesUnordered};
use std::{fmt::Write, time::Instant};

use super::{PlannedWorld, elapsed_ms, trace::AttemptTrace, writer_context::WriterContext};

pub(super) struct ReviewPipeline<'a, W, C> {
    pub(super) storage: &'a Storage,
    pub(super) writer: &'a W,
    pub(super) corrector: &'a C,
    pub(super) prompts: &'a PromptConfig,
}
impl<W: WriterClient, C: CorrectorClient> ReviewPipeline<'_, W, C> {
    #[allow(clippy::too_many_lines)]
    pub(super) async fn generate_reviewed(
        &self,
        context: &ContextDraft,
        input: &str,
        request_id: &str,
        plan: &PlannedWorld,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Reviewed> {
        let attempt_id = trace.attempt_id();
        let turn = context.transcript.len() + 1;
        let proposals = plan
            .snapshot
            .as_ref()
            .and_then(|s| s.drama.as_ref())
            .map(|s| crate::proposal_feedback::catalog(s, turn))
            .unwrap_or_default();
        let mut feedback_snapshot = plan.snapshot.clone();
        let mut rejections = feedback_snapshot
            .as_ref()
            .and_then(|s| s.drama.as_ref())
            .map(|s| s.creative.proposal_rejections.clone())
            .unwrap_or_default();
        let previous_rejections = rejections.len();
        let (mut world_writer, mut world_authority) = crate::proposal_feedback::render_inputs(
            &plan.writer_input,
            &plan.authoritative_input,
            feedback_snapshot.as_ref(),
            &proposals,
            &rejections,
            turn,
        )?;
        let writer_instructions = render_player_character(
            &self.prompts.writer.instructions,
            &context.session.player_character,
        );
        let corrector_instructions = render_player_character(
            &self.prompts.corrector.instructions,
            &context.session.player_character,
        );
        let verification_instructions = render_player_character(
            &self.prompts.corrector.verification,
            &context.session.player_character,
        );
        let writer_context = WriterContext {
            storage: self.storage,
            writer: self.writer,
        };
        let committed_boundary = context.transcript.len();
        let mut writer_history = writer_context.writer_history(context, 0).await?;
        let writer_logical_context = |history: &[ModelContent], input: &str| LogicalContext {
            input_binding: crate::inference::InputBinding::Whole,
            authority: Some(logical_authority(
                context, attempt_id, request_id, "writer", true, 0,
            )),
            kind: ContextKind::History,
            fixed: vec![ModelContent::user_text(writer_context_cache_prefix(
                context,
            ))],
            history: history.to_vec(),
            input: input.into(),
        };
        let mut draft_input = writer_tail(
            context,
            committed_boundary,
            input,
            self.prompts.writer.options_enabled,
        );
        draft_input.push_str(&world_writer);
        if let Some(styles) = &self.prompts.writer.expression_styles {
            let boundary = format!(
                "{}:{}",
                self.storage.root_session_id(&context.session.id).await?,
                context.session.last_turn_id.as_deref().unwrap_or("initial")
            );
            let draws = styles.draw(&boundary, &context.session.player_character);
            let draws_json = serde_json::to_string(&draws)?;
            trace
                .record_stage(
                    "expression_draw",
                    "local",
                    "equal_weight_rng",
                    &draws_json,
                    ModelMetrics::default(),
                )
                .await?;
            draft_input.push_str("\n\n## 本轮独立表达签\n");
            draft_input.push_str(&draws_json);
            draft_input.push_str("\n表达签只用于人物本轮实际发生的表达，不要求人物出场、发言或使用。不需要先抽中人设侧面；先依完整人设、当前情境与已有方向形成反应，再在相容落点局部采用。没有落点或与当前状态冲突时可不用。不得为了兑现签新增情绪、欲望、疑问、事件或互动对象；保留实际需要的回应、感谢与赞美。omit 与玩家控制边界优先，不借表达签恢复被省略人物的独立对白、动作或静默姿态。自然表达不另加手法，不默认每轮重演旧的表达套路。签是创作提示，不是世界事实或必须兑现的审校要求。");
        }
        let player = &context.session.player_character;
        let boundary = format!(
            "{}:{}",
            self.storage.root_session_id(&context.session.id).await?,
            context.session.last_turn_id.as_deref().unwrap_or("initial")
        );
        let corrector_cache_prefix = context_cache_prefix(context);
        let recent_history =
            recent_transcript_input(context, self.prompts.corrector.sliding_window_turns);
        let recognizer = super::balance::Recognizer {
            context,
            instructions: &corrector_instructions,
            request_id,
            attempt_id,
            cache_prefix: &corrector_cache_prefix,
            recent_history: &recent_history,
            window_turns: self.prompts.corrector.sliding_window_turns,
        };
        let balance = self.prompts.corrector.balance.as_ref();
        let mut balance_history = match balance {
            Some(config) => Some(self.balance_history(context, config).await?),
            None => None,
        };
        push_turn_reminder(&mut draft_input, &self.prompts.writer);
        // Labels of committed turns not yet recognized are filled in while the Writer drafts.
        let backfill = async {
            match (balance, &balance_history) {
                (Some(config), Some(history)) if !history.missing.is_empty() => self
                    .recognize(&recognizer, config, "", &history.missing)
                    .await
                    .map(Some),
                _ => Ok(None),
            }
        };
        let first_context = writer_logical_context(&writer_history, &draft_input);
        let (draft_output, backfill) = futures::join!(
            self.writer.write_context(
                &writer_instructions,
                &first_context,
                self.prompts.writer.options_enabled,
                self.prompts.writer.thinking_enabled,
            ),
            backfill
        );
        let draft_output = draft_output?;
        draft_output.value.validate(
            self.prompts.writer.options_enabled,
            &context.session.player_character,
        )?;
        trace
            .record_model_stage(
                "writer_draft",
                self.writer.backend_name(),
                self.writer.model_name(),
                &draft_output,
            )
            .await?;
        if let (Some(config), Some(history), Some((output, labels, _))) =
            (balance, balance_history.as_mut(), backfill?)
        {
            trace
                .record_model_stage(
                    "balance_recognition_history",
                    self.corrector.backend_name(),
                    self.corrector.model_name(),
                    &output,
                )
                .await?;
            let labels = history.complete(labels);
            self.storage
                .save_balance_labels(&config.version, &labels)
                .await?;
        }
        // Missing a positive relation expression is not a violation. Keep the first draft;
        // concrete character issues and frequency drift still go through audits and revision.
        let recognized_narrative = draft_output.value.narrative.clone();
        // Keep the provider-native response only inside this attempt. It lets a revision resume
        // the draft's reasoning without carrying opaque thought state into future story turns.
        let draft_response = writer_response(
            &draft_output,
            self.prompts.writer.revision_thought_signatures,
        )?;
        tracing::info!(
            attempt_id = %attempt_id,
            duration_ms = draft_output.metrics.duration_ms,
            request_attempts = draft_output.metrics.request_attempts,
            retry_wait_ms = draft_output.metrics.retry_wait_ms,
            input_tokens = draft_output.usage.input_tokens,
            cached_input_tokens = draft_output.usage.cached_input_tokens,
            cache_write_input_tokens = draft_output.usage.cache_write_input_tokens,
            output_tokens = draft_output.usage.output_tokens,
            visible_output_tokens = draft_output.usage.visible_output_tokens,
            reasoning_tokens = draft_output.usage.reasoning_tokens,
            "writer draft completed"
        );
        writer_history.push(ModelContent::user_text(draft_input.clone()));
        writer_history.push(draft_response.clone());

        let corrector_committed_history = anchored_transcript_input(context, committed_boundary);
        let full_shared =
            corrector_shared_input(context, committed_boundary, input, &draft_output.value)
                + &world_authority;
        let recent_shared =
            corrector_candidate_input(context, input, &draft_output.value) + &world_authority;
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
                &corrector_instructions,
                request_id,
                &corrector_cache_prefix,
                &corrector_committed_history,
                &recent_history,
                &full_shared,
                &recent_shared,
                voice_window.as_ref(),
                &proposals,
                trace,
            ),
            candidate_recognition
        );
        let (audit_outputs, parallel_wall_ms) = audits_result?;
        let candidate_labels = match candidate_recognition? {
            Some((output, _, labels)) => {
                trace
                    .record_model_stage(
                        "balance_recognition",
                        self.corrector.backend_name(),
                        self.corrector.model_name(),
                        &output,
                    )
                    .await?;
                labels
            }
            None => Vec::new(),
        };
        let voice_decision = if let Some(window) = &voice_window {
            let assessment = self
                .prompts
                .corrector
                .audits
                .iter()
                .zip(&audit_outputs)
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
                &boundary,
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
        };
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
            .zip(&audit_outputs)
            .map(|(prompt, output)| (prompt.name.as_str(), &output.value))
            .collect::<Vec<_>>();
        if let Some(audit) = &voice_audit {
            audits.push(("voice_style_frequency", audit));
        }
        let mut balance_note = None;
        let balance_audit = if let (Some(config), Some(history)) = (balance, &balance_history) {
            let decisions = config.suppress(
                &history.labels(),
                &candidate_labels,
                &candidate_speech,
                &boundary,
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
                &proposals,
                audit.requires_revision,
            )?;
            crate::proposal_feedback::merge(
                &mut rejections,
                &proposals,
                &audit.proposal_rejections,
                source,
                turn,
            )?;
        }
        if let Some(state) = feedback_snapshot.as_mut().and_then(|s| s.drama.as_mut()) {
            crate::proposal_feedback::apply(state, &rejections[previous_rejections..]);
        }
        (world_writer, world_authority) = crate::proposal_feedback::render_inputs(
            &plan.writer_input,
            &plan.authoritative_input,
            feedback_snapshot.as_ref(),
            &proposals,
            &rejections,
            turn,
        )?;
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
        let (final_result, final_writer_response) = if needs_revision {
            let mut original_repair = repair_instructions(&audits);
            if let Some(decision) = &voice_decision
                && decision.disallowed
                && !decision.requires_revision
            {
                original_repair.push_str("\n本轮 runtime 声线抽签已禁止香草技术腔。候选原本没有此风格；修复其他问题时也不得新引入该风格，不重新抽签。\n");
            }
            if let Some(note) = &balance_note {
                original_repair.push('\n');
                original_repair.push_str(note);
            }
            // Final verification checks consistency repairs only; effect-class suppressions are
            // soft: a leftover line never fails verification or forces another round.
            let mut original_hard = verification_scope(&audits);
            let requirements = rejection_requirements(&rejections[previous_rejections..]);
            original_repair.push_str(&requirements);
            original_hard.push_str(&requirements);
            let mut active_repair = original_repair.clone();
            let mut active_hard = original_hard.clone();
            let mut candidate = draft_output.value.clone();
            let mut accepted = None;
            for round in 1..=MAX_REVISION_ROUNDS {
                let mut revision_input = writer_revision_input(
                    context,
                    committed_boundary,
                    input,
                    &candidate,
                    &active_repair,
                    self.prompts.writer.options_enabled,
                );

                revision_input.push_str(&world_writer);
                push_turn_reminder(&mut revision_input, &self.prompts.writer);
                let revised = self
                    .writer
                    .write_context(
                        &writer_instructions,
                        &writer_logical_context(&writer_history, &revision_input),
                        self.prompts.writer.options_enabled,
                        self.prompts.writer.thinking_enabled,
                    )
                    .await?;
                let revised_response =
                    writer_response(&revised, self.prompts.writer.revision_thought_signatures)?;
                writer_history.push(ModelContent::user_text(revision_input));
                writer_history.push(revised_response.clone());
                revised.value.validate(
                    self.prompts.writer.options_enabled,
                    &context.session.player_character,
                )?;
                let revision_stage = if round == 1 {
                    "writer_revision".to_owned()
                } else {
                    format!("writer_revision_{round}")
                };
                trace
                    .record_model_stage(
                        &revision_stage,
                        self.writer.backend_name(),
                        self.writer.model_name(),
                        &revised,
                    )
                    .await?;

                tracing::info!(
                    attempt_id = %attempt_id,
                    revision_round = round,
                    duration_ms = revised.metrics.duration_ms,
                    request_attempts = revised.metrics.request_attempts,
                    retry_wait_ms = revised.metrics.retry_wait_ms,
                    input_tokens = revised.usage.input_tokens,
                    cached_input_tokens = revised.usage.cached_input_tokens,
                    cache_write_input_tokens = revised.usage.cache_write_input_tokens,
                    output_tokens = revised.usage.output_tokens,
                    visible_output_tokens = revised.usage.visible_output_tokens,
                    reasoning_tokens = revised.usage.reasoning_tokens,
                    "writer revision completed"
                );

                let verification_shared =
                    corrector_context_input(context, committed_boundary, input) + &world_authority;
                let verification_context = LogicalContext {
                    input_binding: crate::inference::InputBinding::Whole,
                    authority: Some(logical_authority(
                        context,
                        attempt_id,
                        request_id,
                        "verification",
                        true,
                        self.prompts.corrector.sliding_window_turns,
                    )),
                    kind: ContextKind::Snapshot,
                    fixed: vec![ModelContent::user_text(&corrector_cache_prefix)],
                    history: vec![ModelContent::user_text(&corrector_committed_history)],
                    input: CallInput::Parts(vec![
                        InputPart::cached(&verification_shared),
                        InputPart::text(&verification_input(
                            &active_hard,
                            &draft_output.value,
                            &candidate,
                            &revised.value,
                        )),
                    ]),
                };
                let continuity_prompt = &self.prompts.corrector.audits[0];
                let continuity_question = render_player_character(
                    &continuity_prompt.question,
                    &context.session.player_character,
                );
                let revised_shared =
                    corrector_shared_input(context, committed_boundary, input, &revised.value)
                        + &world_authority;
                let continuity_context = LogicalContext {
                    input_binding: crate::inference::InputBinding::Whole,
                    authority: Some(logical_authority(
                        context,
                        attempt_id,
                        request_id,
                        "audit:continuity_reality",
                        true,
                        self.prompts.corrector.sliding_window_turns,
                    )),
                    kind: ContextKind::Snapshot,
                    fixed: vec![ModelContent::user_text(&corrector_cache_prefix)],
                    history: vec![ModelContent::user_text(&corrector_committed_history)],
                    input: CallInput::Parts(vec![
                        InputPart::cached(&revised_shared),
                        InputPart::text(audit_input()),
                    ]),
                };
                // Both checks read this revision independently. Preserve both
                // results for diagnostics; committing still requires both to pass.
                let (verification, continuity) = futures::join!(
                    checked_verification(
                        self.corrector,
                        &proposals,
                        &corrector_instructions,
                        &verification_instructions,
                        &verification_context
                    ),
                    checked_audit(
                        self.corrector,
                        &proposals,
                        &corrector_instructions,
                        &continuity_question,
                        &continuity_context
                    ),
                );
                let verification_stage = if round == 1 {
                    "verification".to_owned()
                } else {
                    format!("verification_{round}")
                };
                if let Ok(output) = &verification {
                    trace
                        .record_model_stage(
                            &verification_stage,
                            self.corrector.backend_name(),
                            self.corrector.model_name(),
                            output,
                        )
                        .await?;
                }
                if let Ok(output) = &continuity {
                    trace
                        .record_model_stage(
                            &format!("revision_continuity_{round}"),
                            self.corrector.backend_name(),
                            self.corrector.model_name(),
                            output,
                        )
                        .await?;
                }
                let verification = verification?;
                let continuity = continuity?;
                let old_count = rejections.len();
                crate::proposal_feedback::merge(
                    &mut rejections,
                    &proposals,
                    &verification.value.proposal_rejections,
                    "verification",
                    turn,
                )?;
                crate::proposal_feedback::merge(
                    &mut rejections,
                    &proposals,
                    &continuity.value.proposal_rejections,
                    "revision_continuity",
                    turn,
                )?;
                if let Some(state) = feedback_snapshot.as_mut().and_then(|s| s.drama.as_mut()) {
                    crate::proposal_feedback::apply(state, &rejections[previous_rejections..]);
                }
                (world_writer, world_authority) = crate::proposal_feedback::render_inputs(
                    &plan.writer_input,
                    &plan.authoritative_input,
                    feedback_snapshot.as_ref(),
                    &proposals,
                    &rejections,
                    turn,
                )?;
                if rejections.len() > old_count {
                    let requirements = rejection_requirements(&rejections[old_count..]);
                    original_repair.push_str(&requirements);
                    original_hard.push_str(&requirements);
                }
                tracing::debug!(attempt_id = %attempt_id, revision_round = round,
                    passed = verification.value.passed, review = %verification.value.review,
                    "corrector verification result");
                if verification.value.passed {
                    if !continuity.value.requires_revision {
                        let mut revised = revised.value;
                        revised.elapsed_minutes =
                            continuity.value.elapsed_minutes.ok_or_else(|| {
                                Error::InvalidModelOutput(
                                    "revised continuity audit did not return elapsed_minutes"
                                        .into(),
                                )
                            })?;
                        accepted = Some((revised, revised_response));
                        break;
                    }
                    if round == MAX_REVISION_ROUNDS {
                        return Err(Error::InvalidModelOutput(format!(
                            "revised continuity audit failed after {MAX_REVISION_ROUNDS} revision rounds: {}",
                            continuity.value.review
                        )));
                    }
                    active_repair = verification_repair_instructions(
                        &original_repair,
                        &continuity.value.review,
                    );
                    active_hard =
                        verification_repair_instructions(&original_hard, &continuity.value.review);
                    candidate = revised.value;
                    continue;
                }
                if round == MAX_REVISION_ROUNDS {
                    return Err(Error::InvalidModelOutput(format!(
                        "corrector verification failed after {MAX_REVISION_ROUNDS} revision rounds: {}",
                        verification.value.review
                    )));
                }
                active_repair =
                    verification_repair_instructions(&original_repair, &verification.value.review);
                active_hard =
                    verification_repair_instructions(&original_hard, &verification.value.review);
                candidate = revised.value;
            }
            accepted.expect("a passing verification sets the accepted revision")
        } else {
            let mut draft = draft_output.value;
            draft.elapsed_minutes = audited_elapsed_minutes;
            (draft, draft_response)
        };

        // Candidate labels are cached at commit only when the committed text is what was
        // recognized; otherwise the next turn's backfill recognizes the final text.
        let balance_labels = (balance.is_some() && final_result.narrative == recognized_narrative)
            .then_some(candidate_labels);
        Ok(Reviewed {
            draft: final_result,
            response: final_writer_response,
            balance_labels,
            proposal_rejections: rejections.into_iter().skip(previous_rejections).collect(),
        })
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

pub(super) fn logical_authority(
    context: &ContextDraft,
    attempt_id: &str,
    request_id: &str,
    lane: &str,
    full_context: bool,
    sliding_window_turns: usize,
) -> Authority {
    let start = if full_context {
        0
    } else {
        context
            .transcript
            .len()
            .saturating_sub(sliding_window_turns)
    };
    Authority {
        session_id: context.session.id.clone(),
        attempt_id: Some(attempt_id.into()),
        request_id: request_id.into(),
        lane: lane.into(),
        parent_turn_id: context.session.last_turn_id.clone(),
        context_revision: context.session.context_revision,
        committed_turn_ids: context.transcript[start..]
            .iter()
            .map(|e| e.turn.id.clone())
            .collect(),
    }
}

fn writer_response<T: serde::Serialize>(
    output: &WriterOutput<T>,
    preserve_revision_thought_signature: bool,
) -> Result<ModelContent> {
    let response = match &output.context {
        Some(response) => response.clone(),
        None => ModelContent::model_text(serde_json::to_string(&output.value)?),
    };
    Ok(if preserve_revision_thought_signature {
        response
    } else {
        response.without_thought_signatures()
    })
}

const MAX_REVISION_ROUNDS: usize = 3;

/// Turn-local writing rules go last in every Writer input: placed in the system instructions
/// they were not followed (line-density rule: median line 42 vs 33 when appended per turn).
fn push_turn_reminder(input: &mut String, writer: &crate::prompt_config::WriterPrompt) {
    if let Some(reminder) = &writer.turn_reminder {
        input.push_str("\n\n");
        input.push_str(reminder.trim_end());
    }
}

/// Committed-turn result of the review pipeline.
pub(super) struct Reviewed {
    pub(super) proposal_rejections: Vec<crate::proposal_feedback::RejectionRecord>,
    pub(super) draft: crate::runtime_types::TurnDraft,
    pub(super) response: ModelContent,
    /// Balance labels of `draft`, when they were recognized on exactly this text.
    pub(super) balance_labels: Option<Vec<crate::balance::Label>>,
}

const BALANCE_AUDIT: &str = "balance_frequency";
/// Effect-class runtime suppressions; final verification does not check their completion.
const SOFT_AUDITS: [&str; 2] = ["voice_style_frequency", BALANCE_AUDIT];

fn verification_scope(audits: &[(&str, &AuditResult)]) -> String {
    let hard: Vec<_> = audits
        .iter()
        .filter(|(name, _)| !SOFT_AUDITS.contains(name))
        .copied()
        .collect();
    let mut text = if hard.iter().any(|(_, a)| a.requires_revision) {
        repair_instructions(&hard)
    } else {
        "本轮没有一致性修复要求。\n".to_owned()
    };
    let soft: Vec<_> = audits
        .iter()
        .filter(|(name, a)| SOFT_AUDITS.contains(name) && a.requires_revision)
        .copied()
        .collect();
    if !soft.is_empty() {
        text.push_str("\n## 已授权的软调整（不作落实检查）\n\n以下目标已授权相关台词、态度、笑点及互动方式的局部改变或删除。这些变化不属于无关改写，不得要求恢复原本被调整的表现。软约束残留不判失败；仍检查无关事实改写、玩家控制权及新引入的实质错误。\n");
        for (name, audit) in soft {
            let _ = write!(text, "\n### [{name}]\n\n{}\n", audit.review.trim());
        }
    }
    text
}

fn rejection_requirements(records: &[crate::proposal_feedback::RejectionRecord]) -> String {
    if records.is_empty() {
        return String::new();
    }
    format!(
        "\n必须消除以下被否决提案的错误前提，保留既定事实与相容内容，不按原提案恢复。终验检查实际消除错误，不要求逐字落实建议：\n{}",
        crate::proposal_feedback::feedback_input(records)
    )
}

// Match the planner's bounded protocol-correction allowance. Normal successful
// audits still use one call; retries never become gameplay state or a new draw.
macro_rules! checked_feedback {
    ($name:ident, $method:ident, $ty:ty, $flag:ident, $revision_value:expr) => {
        async fn $name<C: CorrectorClient>(
            client: &C,
            proposals: &[crate::proposal_feedback::Proposal],
            instructions: &str,
            question: &str,
            context: &LogicalContext,
        ) -> crate::Result<CorrectorOutput<$ty>> {
            let mut repair = context.clone();
            let mut usage = crate::runtime_types::Usage::ZERO;
            let mut duration_ms = 0;
            let mut request_attempts = 0;
            let mut retry_wait_ms = 0;
            let instructions = if instructions.contains(crate::proposal_feedback::INSTRUCTIONS) { instructions.to_owned() } else { format!("{instructions}{}", crate::proposal_feedback::INSTRUCTIONS) };
            for round in 0..=2 {
                let result = client.$method(&instructions, question, &repair).await;
                let (error, rejected) = match result {
                    Ok(mut output) => {
                        usage += &output.usage;
                        duration_ms += output.metrics.duration_ms;
                        request_attempts += output.metrics.request_attempts;
                        retry_wait_ms += output.metrics.retry_wait_ms;
                        match crate::proposal_feedback::validate(&output.value.proposal_rejections, proposals, output.value.$flag == $revision_value) {
                            Ok(()) => {
                                output.usage = usage;
                                output.metrics = ModelMetrics { duration_ms, request_attempts, retry_wait_ms };
                                return Ok(output);
                            }
                            Err(error) => (error, serde_json::to_value(&output.value)?),
                        }
                    }
                    Err(error) => return Err(error),
                };
                if round == 2 { return Err(error); }
                tracing::warn!(%error, %rejected, round, "corrector proposal feedback protocol correction");
                repair.input = CallInput::Parts(vec![
                    InputPart::text(context.input.text()),
                    InputPart::text(format!("\nprotocol_correction: {}", serde_json::json!({"error":error.to_string(),"rejected_output":rejected}))),
                ]);
            }
            unreachable!()
        }
    }
}
checked_feedback!(
    checked_audit,
    audit_context,
    AuditResult,
    requires_revision,
    true
);
checked_feedback!(
    checked_verification,
    verify_context,
    crate::runtime_types::VerificationResult,
    passed,
    false
);
