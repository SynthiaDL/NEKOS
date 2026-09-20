use futures::future::join_all;
use rand::{Rng as _, seq::SliceRandom as _};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::Arc, time::Instant};
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::{
    Error, Result,
    model_client::{CorrectorClient, CorrectorScope, ModelMetrics, ModelOutput, WriterClient},
    model_input::{
        anchored_transcript_input, audit_input, context_cache_prefix, corrector_candidate_input,
        corrector_shared_input, director_audit_instructions, director_input,
        director_repair_instructions, recent_transcript_input, repair_instructions,
        verification_input, verification_repair_instructions, writer_cache_prefix,
        writer_context_cache_prefix, writer_revision_input, writer_tail,
    },
    prompt_config::PromptConfig,
    runtime_types::{
        AuditResult, CompletedTurn, ContextDraft, DirectorDecision, DirectorKind, DirectorLane,
        DirectorOutcome, DirectorResolution, DirectorResult, GenerationAttempt, GenerationStage,
        PendingTurn, SocialProposalStatus, Usage, WriterCache, WriterContent,
    },
    storage::Storage,
};

const CACHE_TTL_SECONDS: u64 = 3600;
const CACHE_RENEW_BEFORE_MINUTES: i64 = 15;
const CACHE_TAIL_TOKEN_THRESHOLD: u64 = 8192;
const CACHE_ESTIMATE_CHECK_THRESHOLD: u64 = 6144;
const MAX_REVISION_ROUNDS: usize = 3;

#[cfg(test)]
use crate::runtime_types::{
    DirectorRollStep, DirectorVisibility, SocialBeat, SocialDecisionMetadata, SocialEdgeKind,
    SocialNovelty, SocialProposal, SocialThreadAction,
};

fn corrector_scope(
    context: &ContextDraft,
    attempt_id: &str,
    request_id: &str,
    lane: &str,
    full_context: bool,
    cache_key: &str,
    lane_instructions: &str,
) -> CorrectorScope {
    let mut hasher = Sha256::new();
    hasher.update(cache_key.as_bytes());
    hasher.update(lane.as_bytes());
    hasher.update(lane_instructions.as_bytes());
    hasher.update([u8::from(full_context)]);
    hasher.update(context.session.context_revision.to_le_bytes());
    let start = if full_context {
        0
    } else {
        context.transcript.len().saturating_sub(5)
    };
    CorrectorScope {
        session_id: context.session.id.clone(),
        attempt_id: attempt_id.to_owned(),
        request_id: request_id.to_owned(),
        lane: lane.to_owned(),
        parent_turn_id: context.session.last_turn_id.clone(),
        context_revision: context.session.context_revision,
        config_fingerprint: format!("{:x}", hasher.finalize()),
        full_context,
        authoritative_turn_ids: context.transcript[start..]
            .iter()
            .map(|entry| entry.turn.id.clone())
            .collect(),
        developer_instructions: lane_instructions.to_owned(),
    }
}

pub struct Orchestrator<W, C> {
    storage: Storage,
    writer: W,
    corrector: C,
    prompts: PromptConfig,
    session_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl<W: WriterClient, C: CorrectorClient> Orchestrator<W, C> {
    pub fn new(storage: Storage, writer: W, corrector: C, prompts: PromptConfig) -> Self {
        Self {
            storage,
            writer,
            corrector,
            prompts,
            session_locks: Mutex::new(HashMap::new()),
        }
    }

    pub async fn run_turn(
        &self,
        session_id: &str,
        input: &str,
        request_id: Option<&str>,
    ) -> Result<CompletedTurn> {
        let input = self.resolve_option(session_id, input).await?;
        let request_id = request_id.map_or_else(|| Uuid::now_v7().to_string(), str::to_owned);
        if let Some(existing) = self
            .storage
            .completed_by_request(session_id, &request_id)
            .await?
        {
            return Ok(existing);
        }
        let initial_context = self.storage.load_context(session_id).await?;
        let _session_guard = if self.corrector.serializes_session_attempts() {
            let lock = {
                let mut locks = self.session_locks.lock().await;
                Arc::clone(
                    locks
                        .entry(session_id.to_owned())
                        .or_insert_with(|| Arc::new(Mutex::new(()))),
                )
            };
            let guard = lock.lock_owned().await;
            if let Some(existing) = self
                .storage
                .completed_by_request(session_id, &request_id)
                .await?
            {
                return Ok(existing);
            }
            let current = self.storage.get_session(session_id).await?;
            if current.last_turn_id != initial_context.session.last_turn_id {
                return Err(Error::ConcurrentTurnConflict);
            }
            Some(guard)
        } else {
            None
        };
        let context = if self.corrector.serializes_session_attempts() {
            self.storage.load_context(session_id).await?
        } else {
            initial_context
        };
        if context.session.player_character.trim().is_empty() {
            return Err(Error::MissingPlayerCharacter);
        }
        let attempt_id = Uuid::now_v7().to_string();
        let started_at = Instant::now();
        self.storage
            .start_attempt(GenerationAttempt {
                id: attempt_id.clone(),
                session_id: session_id.to_owned(),
                request_id: request_id.clone(),
                parent_turn_id: context.session.last_turn_id.clone(),
                status: "running".into(),
                error: None,
            })
            .await?;
        tracing::info!(
            attempt_id = %attempt_id,
            session_id = %session_id,
            turn_sequence = context.transcript.len() + 1,
            "turn started"
        );
        let result = self
            .run_attempt(&context, &input, &request_id, &attempt_id)
            .await;
        match &result {
            Ok(turn) => tracing::info!(
                attempt_id = %attempt_id,
                turn_id = %turn.turn_id,
                elapsed_ms = started_at.elapsed().as_millis(),
                "turn committed"
            ),
            Err(error) => {
                tracing::warn!(
                    attempt_id = %attempt_id,
                    elapsed_ms = started_at.elapsed().as_millis(),
                    error = %error,
                    "turn failed; gameplay state was not advanced"
                );
                if let Err(record_error) = self
                    .storage
                    .fail_attempt(&attempt_id, &error.to_string())
                    .await
                {
                    tracing::error!(%attempt_id, error = %record_error, "failed to persist generation failure");
                }
            }
        }
        result
    }

    #[allow(clippy::too_many_lines)]
    async fn run_attempt(
        &self,
        context: &ContextDraft,
        input: &str,
        request_id: &str,
        attempt_id: &str,
    ) -> Result<CompletedTurn> {
        let cache_started_at = Instant::now();
        let (cache, anchor_index, cache_event, cache_detail) =
            self.ensure_writer_cache(context).await?;
        let cache_duration_ms = elapsed_ms(cache_started_at);
        let mut stage_index = 0;
        let mut usage = Vec::new();
        let facet_state = self
            .storage
            .facet_misses(context.session.last_turn_id.clone())
            .await?;
        let mut facet_decision = if self.prompts.director.enabled {
            self.plan_facet(
                context,
                input,
                request_id,
                attempt_id,
                &facet_state,
                None,
                1,
                &mut stage_index,
                &mut usage,
            )
            .await?
        } else {
            None
        };
        if let Some(event) = cache_event {
            self.record_stage(
                attempt_id,
                &mut stage_index,
                &event,
                "gemini",
                self.writer.model_name(),
                &cache_detail,
                Usage::ZERO,
                ModelMetrics {
                    duration_ms: cache_duration_ms,
                    request_attempts: 0,
                    retry_wait_ms: 0,
                },
            )
            .await?;
            tracing::info!(
                attempt_id = %attempt_id,
                event = %event,
                cached_tokens = cache.as_ref().map_or(0, |cache| cache.cached_tokens),
                duration_ms = cache_duration_ms,
                anchor_turn = cache
                    .as_ref()
                    .and_then(|cache| cache.anchor_turn_id.as_deref())
                    .unwrap_or("none"),
                "writer cache strategy selected"
            );
        }
        let cache_name = cache.as_ref().map(|cache| cache.cache_name.as_str());
        let mut writer_history = self.writer_history(context, anchor_index).await?;
        let mut draft_input = if cache_name.is_some() {
            writer_tail(
                context,
                anchor_index,
                input,
                self.prompts.writer.options_enabled,
            )
        } else {
            format!(
                "{}\n\n{}",
                writer_cache_prefix(context, anchor_index),
                writer_tail(
                    context,
                    anchor_index,
                    input,
                    self.prompts.writer.options_enabled,
                )
            )
        };
        if let Some(decision) = &facet_decision {
            draft_input.push_str("\n\n");
            draft_input.push_str(&director_audit_instructions(decision));
        }
        let draft_output = self
            .writer
            .write(
                &self.prompts.writer.instructions,
                &writer_history,
                &draft_input,
                cache_name,
                self.prompts.writer.options_enabled,
                self.prompts.writer.thinking_enabled,
            )
            .await?;
        let draft_response =
            writer_response(&draft_output, self.prompts.writer.replay_thought_signatures)?;
        draft_output.value.validate(
            self.prompts.writer.options_enabled,
            &context.session.player_character,
        )?;
        self.record_model_stage(
            attempt_id,
            &mut stage_index,
            "writer_draft",
            "gemini",
            self.writer.model_name(),
            &draft_output,
        )
        .await?;
        tracing::info!(
            attempt_id = %attempt_id,
            duration_ms = draft_output.metrics.duration_ms,
            request_attempts = draft_output.metrics.request_attempts,
            retry_wait_ms = draft_output.metrics.retry_wait_ms,
            story_elapsed_minutes = draft_output.value.elapsed_minutes,
            input_tokens = draft_output.usage.input_tokens,
            cached_input_tokens = draft_output.usage.cached_input_tokens,
            output_tokens = draft_output.usage.output_tokens,
            visible_output_tokens = draft_output.usage.visible_output_tokens,
            reasoning_tokens = draft_output.usage.reasoning_tokens,
            "writer draft completed"
        );
        writer_history.push(WriterContent::user_text(draft_input.clone()));
        writer_history.push(draft_response.clone());
        usage.push(draft_output.usage.clone());
        let corrector_cache_prefix = context_cache_prefix(context);
        let corrector_anchored_history = anchored_transcript_input(context, anchor_index);
        let root_session_id = self.storage.root_session_id(&context.session.id).await?;
        let cache_key = corrector_cache_key(
            &root_session_id,
            self.corrector.model_name(),
            &self.prompts.corrector.instructions,
            context,
        );
        let base_full_shared =
            corrector_shared_input(context, anchor_index, input, &draft_output.value);
        let recent_history =
            recent_transcript_input(context, self.prompts.corrector.sliding_window_turns);
        let base_recent_shared = corrector_candidate_input(context, input, &draft_output.value);
        let mut locked_contingencies: Option<Vec<DirectorDecision>> = None;
        let mut locked_social: Option<Vec<DirectorDecision>> = None;
        let mut retry_feedback: Option<String> = None;
        let mut rejection_history = Vec::new();
        let max_plan_rounds = if self.prompts.director.enabled {
            self.prompts.director.max_plan_attempts
        } else {
            1
        };
        let mut accepted_bundle = None;
        for plan_round in 1..=max_plan_rounds {
            let mut director_decisions = Vec::new();
            if self.prompts.director.enabled {
                if plan_round > 1 && locked_social.is_none() {
                    facet_decision = self
                        .plan_facet(
                            context,
                            input,
                            request_id,
                            attempt_id,
                            &facet_state,
                            retry_feedback.as_deref(),
                            plan_round,
                            &mut stage_index,
                            &mut usage,
                        )
                        .await?;
                }
                // A social-only rejection must not rerun the accepted contingency planner.
                if locked_contingencies.is_none() {
                    let mut director_output = self
                        .corrector
                        .direct_scoped(
                            corrector_scope(
                                context,
                                attempt_id,
                                request_id,
                                &format!("director:{plan_round}"),
                                true,
                                &cache_key,
                                &self.prompts.director.instructions,
                            ),
                            &corrector_cache_prefix,
                            &corrector_anchored_history,
                            &base_full_shared,
                            &director_input(&self.prompts.director, retry_feedback.as_deref()),
                            &format!("{}:director", context.session.id),
                        )
                        .await?;
                    director_output.value = director_output.value.normalized();
                    // Social is now owned by the pre-Writer facet scheduler, never adopted from this draft.
                    director_output.value.social =
                        crate::runtime_types::DirectorPlan::no_roll("facet scheduler owns social")
                            .social;
                    let plan_stage = if plan_round == 1 {
                        "director_plan".to_owned()
                    } else {
                        format!("director_plan_{plan_round}")
                    };
                    self.record_model_stage(
                        attempt_id,
                        &mut stage_index,
                        &plan_stage,
                        self.corrector.backend_name(),
                        self.corrector.model_name(),
                        &director_output,
                    )
                    .await?;
                    usage.push(director_output.usage.clone());
                    director_output.value.validate(
                        self.prompts.director.max_options,
                        self.prompts.director.max_contingency_nodes,
                    )?;
                    tracing::info!(
                        attempt_id = %attempt_id,
                        plan_round,
                        duration_ms = director_output.metrics.duration_ms,
                        request_attempts = director_output.metrics.request_attempts,
                        retry_wait_ms = director_output.metrics.retry_wait_ms,
                        input_tokens = director_output.usage.input_tokens,
                        cached_input_tokens = director_output.usage.cached_input_tokens,
                        output_tokens = director_output.usage.output_tokens,
                        contingency_nodes = director_output.value.contingencies.len(),
                        social_status = ?director_output.value.social.status,
                        "director plan completed"
                    );
                    let contingencies = roll_contingency_nodes(
                        &context.session.id,
                        request_id,
                        attempt_id,
                        director_output.value.contingencies,
                    )?;
                    locked_contingencies = Some(contingencies);
                }
                let mut contingencies = locked_contingencies.clone().unwrap_or_default();
                let mut social = if let Some(locked) = &locked_social {
                    locked.clone()
                } else {
                    facet_decision.clone().into_iter().collect()
                };
                director_decisions.append(&mut contingencies);
                director_decisions.append(&mut social);
                let roll_stage = if plan_round == 1 {
                    "director_roll".to_owned()
                } else {
                    format!("director_roll_{plan_round}")
                };
                self.record_stage(
                    attempt_id,
                    &mut stage_index,
                    &roll_stage,
                    "local",
                    "local_rng",
                    &serde_json::to_string_pretty(&director_decisions)?,
                    Usage::ZERO,
                    ModelMetrics::default(),
                )
                .await?;
                for decision in &director_decisions {
                    if let Some(facet) = crate::facets::metadata(decision) {
                        tracing::info!(attempt_id = %attempt_id, plan_round, lane = "social_facet",
                            decision_id = %decision.id, focus = %facet.plan.focus_character,
                            selected = %facet.selected.id, raw_roll = facet.raw_roll,
                            total_weight = facet.total_weight, "director result resolved");
                        continue;
                    }
                    if let Some(metadata) = &decision.result.social_metadata {
                        tracing::info!(
                            attempt_id = %attempt_id,
                            plan_round,
                            lane = "social",
                            decision_id = %decision.id,
                            status = ?metadata.proposal_status,
                            hazard_before = metadata.hazard_before,
                            hazard_after = metadata.hazard_after,
                            selected_beat = metadata
                                .selected_beat
                                .as_ref()
                                .map_or("-", |beat| beat.id.as_str()),
                            selected_fact = decision.selected_fact.as_deref().unwrap_or("-"),
                            "director result resolved"
                        );
                    } else {
                        tracing::info!(
                            attempt_id = %attempt_id,
                            plan_round,
                            lane = "contingency",
                            decision_id = %decision.id,
                            kind = ?decision.result.kind,
                            resolution = ?decision.result.resolution,
                            raw_roll = ?decision.raw_roll,
                            selected_option = decision.selected_option_id.as_deref().unwrap_or("-"),
                            selected_fact = decision.selected_fact.as_deref().unwrap_or("-"),
                            visibility = ?decision.result.visibility,
                            reveal_condition = %decision.result.reveal_condition,
                            "director result resolved"
                        );
                    }
                }
            }

            let provisional = director_decisions
                .iter()
                .map(director_audit_instructions)
                .filter(|instruction| !instruction.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n");
            let mut audit_full_shared = base_full_shared.clone();
            let mut audit_recent_shared = base_recent_shared.clone();
            let mut facet_shared = corrector_candidate_input(context, input, &draft_output.value);
            facet_shared.push_str(&crate::facets::observation_input(
                &director_decisions,
                &draft_output.value.narrative,
                true,
            ));
            if !provisional.is_empty() {
                audit_full_shared.push_str("\n\n");
                audit_full_shared.push_str(&provisional);
                audit_recent_shared.push_str("\n\n");
                audit_recent_shared.push_str(&provisional);
            }
            let (audit_outputs, parallel_wall_ms) = self
                .run_audits(
                    context,
                    attempt_id,
                    request_id,
                    &cache_key,
                    &corrector_cache_prefix,
                    &corrector_anchored_history,
                    &recent_history,
                    &audit_full_shared,
                    &audit_recent_shared,
                    &facet_shared,
                    plan_round,
                    &mut stage_index,
                    &mut usage,
                )
                .await?;

            let mut rejected_contingency = false;
            let mut rejected_social = false;
            let mut feedback = Vec::new();
            for (prompt, output) in self.prompts.corrector.audits.iter().zip(&audit_outputs) {
                if prompt.name == "response_selection_drift"
                    && !output.value.director_rejections.is_empty()
                {
                    return Err(Error::InvalidModelOutput(
                        "response_selection_drift may not reject Director decisions".into(),
                    ));
                }
                for rejection in &output.value.director_rejections {
                    if prompt.name == "director_fulfillment"
                        && rejection.lane != DirectorLane::Social
                    {
                        return Err(Error::InvalidModelOutput(
                            "director_fulfillment may reject only social".into(),
                        ));
                    }
                    let decision = director_decisions
                        .iter()
                        .find(|decision| decision.id == rejection.decision_id)
                        .ok_or_else(|| {
                            Error::InvalidModelOutput(format!(
                                "audit rejected unknown Director decision {}",
                                rejection.decision_id
                            ))
                        })?;
                    if decision.selected_fact.is_none() {
                        return Err(Error::InvalidModelOutput(
                            "audit may only reject a material Director result".into(),
                        ));
                    }
                    let actual_lane =
                        if decision.result.kind == DirectorKind::RelationshipInitiative {
                            DirectorLane::Social
                        } else {
                            DirectorLane::Contingency
                        };
                    if rejection.lane != actual_lane {
                        return Err(Error::InvalidModelOutput(format!(
                            "audit assigned Director decision {} to the wrong lane",
                            rejection.decision_id
                        )));
                    }
                    match rejection.lane {
                        DirectorLane::Contingency => rejected_contingency = true,
                        DirectorLane::Social => rejected_social = true,
                    }
                    feedback.push(format!(
                        "audit={} lane={:?} decision_id={} rejected_fact={} reason={}",
                        prompt.name,
                        rejection.lane,
                        rejection.decision_id,
                        decision.selected_fact.as_deref().unwrap_or_default(),
                        rejection.reason
                    ));
                }
            }
            if !rejected_contingency && !rejected_social {
                accepted_bundle = Some((director_decisions, audit_outputs, parallel_wall_ms));
                break;
            }
            if plan_round == max_plan_rounds {
                return Err(Error::InvalidModelOutput(format!(
                    "Director results rejected after {max_plan_rounds} plan rounds: {}",
                    feedback.join(" | ")
                )));
            }
            if rejected_contingency {
                locked_contingencies = None;
            } else {
                locked_contingencies = Some(
                    director_decisions
                        .iter()
                        .filter(|decision| {
                            decision.result.kind != DirectorKind::RelationshipInitiative
                        })
                        .cloned()
                        .collect(),
                );
            }
            if rejected_social {
                locked_social = None;
            } else {
                locked_social = Some(
                    director_decisions
                        .iter()
                        .filter(|decision| {
                            decision.result.kind == DirectorKind::RelationshipInitiative
                        })
                        .cloned()
                        .collect(),
                );
            }
            rejection_history.extend(feedback);
            retry_feedback = Some(format!(
                "本轮仅重做：{}。\n\n累计拒绝记录（以下事实不得再次提出；历史记录不扩大本轮重做范围）：\n{}\n\n已保留 contingency lane 结果（null 表示本轮待重做）：\n{}\n\n已保留 social lane 结果（null 表示本轮待重做）：\n{}\n\n新计划必须与以上已保留结果相容，不得重掷或替换它们。",
                match (rejected_contingency, rejected_social) {
                    (true, true) => "contingency、social",
                    (true, false) => "contingency",
                    (false, true) => "social",
                    (false, false) => unreachable!(),
                },
                rejection_history.join("\n"),
                serde_json::to_string_pretty(&locked_contingencies)?,
                serde_json::to_string_pretty(&locked_social)?,
            ));
        }
        let (mut director_decisions, audit_outputs, parallel_wall_ms) =
            accepted_bundle.expect("bounded Director loop accepts or returns an error");
        let current_director_constraint = director_decisions
            .iter()
            .map(director_repair_instructions)
            .filter(|instruction| !instruction.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        let mut full_shared = base_full_shared;
        if !current_director_constraint.is_empty() {
            full_shared.push_str("\n\n");
            full_shared.push_str(&current_director_constraint);
        }
        let audits = self
            .prompts
            .corrector
            .audits
            .iter()
            .zip(&audit_outputs)
            .map(|(prompt, output)| (&prompt.name[..], &output.value))
            .collect::<Vec<_>>();
        let mut performed = audits
            .iter()
            .find(|(name, _)| *name == "director_fulfillment")
            .map(|(_, audit)| audit.performed_directions.clone())
            .unwrap_or_default();
        let audited_elapsed_minutes = audits
            .first()
            .and_then(|(_, audit)| audit.elapsed_minutes)
            .ok_or_else(|| {
                Error::InvalidModelOutput(
                    "continuity_reality audit did not return elapsed_minutes".into(),
                )
            })?;
        let needs_revision = audits.iter().any(|(_, audit)| audit.requires_revision)
            || director_decisions.iter().any(director_requires_injection);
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
            for decision in &director_decisions {
                let director_repair = director_repair_instructions(decision);
                if !director_repair.is_empty() {
                    original_repair.push('\n');
                    original_repair.push_str(&director_repair);
                    original_repair.push('\n');
                }
            }
            let mut active_repair = original_repair.clone();
            let mut candidate = draft_output.value.clone();
            let mut accepted = None;

            for round in 1..=MAX_REVISION_ROUNDS {
                let revision_input = if cache_name.is_some() {
                    writer_revision_input(
                        context,
                        anchor_index,
                        input,
                        &candidate,
                        &active_repair,
                        self.prompts.writer.options_enabled,
                    )
                } else {
                    format!(
                        "{}\n\n{}",
                        writer_cache_prefix(context, anchor_index),
                        writer_revision_input(
                            context,
                            anchor_index,
                            input,
                            &candidate,
                            &active_repair,
                            self.prompts.writer.options_enabled,
                        )
                    )
                };
                let revised = self
                    .writer
                    .write(
                        &self.prompts.writer.instructions,
                        &writer_history,
                        &revision_input,
                        cache_name,
                        self.prompts.writer.options_enabled,
                        self.prompts.writer.thinking_enabled,
                    )
                    .await?;
                let revised_response =
                    writer_response(&revised, self.prompts.writer.replay_thought_signatures)?;
                writer_history.push(WriterContent::user_text(revision_input));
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
                self.record_model_stage(
                    attempt_id,
                    &mut stage_index,
                    &revision_stage,
                    "gemini",
                    self.writer.model_name(),
                    &revised,
                )
                .await?;
                usage.push(revised.usage.clone());
                tracing::info!(
                    attempt_id = %attempt_id,
                    revision_round = round,
                    duration_ms = revised.metrics.duration_ms,
                    request_attempts = revised.metrics.request_attempts,
                    retry_wait_ms = revised.metrics.retry_wait_ms,
                    story_elapsed_minutes = revised.value.elapsed_minutes,
                    input_tokens = revised.usage.input_tokens,
                    cached_input_tokens = revised.usage.cached_input_tokens,
                    output_tokens = revised.usage.output_tokens,
                    visible_output_tokens = revised.usage.visible_output_tokens,
                    reasoning_tokens = revised.usage.reasoning_tokens,
                    "writer revision completed"
                );

                let verification_shared = format!(
                    "{}{}",
                    full_shared,
                    crate::facets::observation_input(
                        &director_decisions,
                        &revised.value.narrative,
                        false
                    )
                );
                let verification = self
                    .corrector
                    .verify_scoped(
                        corrector_scope(
                            context,
                            attempt_id,
                            request_id,
                            "verification",
                            true,
                            &cache_key,
                            &self.prompts.corrector.verification,
                        ),
                        &corrector_cache_prefix,
                        &corrector_anchored_history,
                        &verification_shared,
                        &verification_input(
                            &self.prompts.corrector.verification,
                            &active_repair,
                            &draft_output.value,
                            &candidate,
                            &revised.value,
                        ),
                        &cache_key,
                    )
                    .await?;
                let verification_stage = if round == 1 {
                    "verification".to_owned()
                } else {
                    format!("verification_{round}")
                };
                self.record_model_stage(
                    attempt_id,
                    &mut stage_index,
                    &verification_stage,
                    self.corrector.backend_name(),
                    self.corrector.model_name(),
                    &verification,
                )
                .await?;
                usage.push(verification.usage.clone());
                tracing::debug!(
                    attempt_id = %attempt_id,
                    revision_round = round,
                    passed = verification.value.passed,
                    elapsed_minutes = verification.value.elapsed_minutes,
                    review = %verification.value.review,
                    "corrector verification result"
                );
                if verification.value.passed {
                    performed = verification.value.performed_directions.clone();
                    tracing::info!(
                        attempt_id = %attempt_id,
                        revision_round = round,
                        duration_ms = verification.metrics.duration_ms,
                        request_attempts = verification.metrics.request_attempts,
                        retry_wait_ms = verification.metrics.retry_wait_ms,
                        input_tokens = verification.usage.input_tokens,
                        cached_input_tokens = verification.usage.cached_input_tokens,
                        output_tokens = verification.usage.output_tokens,
                        visible_output_tokens = verification.usage.visible_output_tokens,
                        reasoning_tokens = verification.usage.reasoning_tokens,
                        "corrector verification passed"
                    );
                    let mut revised = revised.value;
                    revised.elapsed_minutes = verification.value.elapsed_minutes;
                    accepted = Some((revised, revised_response));
                    break;
                }
                if round == MAX_REVISION_ROUNDS {
                    return Err(Error::InvalidModelOutput(format!(
                        "corrector verification failed after {MAX_REVISION_ROUNDS} revision rounds: {}",
                        verification.value.review
                    )));
                }
                active_repair =
                    verification_repair_instructions(&original_repair, &verification.value.review);
                candidate = revised.value;
            }
            accepted.expect("a passing verification sets the accepted revision")
        } else {
            let mut draft = draft_output.value;
            draft.elapsed_minutes = audited_elapsed_minutes;
            (draft, draft_response)
        };

        for decision in &mut director_decisions {
            crate::facets::finalize(
                decision,
                &performed,
                self.prompts.director.facet_compensation_cap,
                &facet_state,
            )?;
            if let Some(meta) = crate::facets::metadata(decision) {
                tracing::info!(attempt_id = %attempt_id, focus = %meta.plan.focus_character,
                    selected = %meta.selected.id, performed = ?meta.performed_directions,
                    misses_after = ?meta.misses_after, "director facet committed state prepared");
            }
        }
        let parent_turn_id = context.session.last_turn_id.clone();
        let turn_sequence = context
            .transcript
            .last()
            .map_or(1, |entry| entry.turn.turn_sequence + 1);
        let end_time = advance_time(&context.current_time, final_result.elapsed_minutes)?;
        let completed = self
            .storage
            .commit_turn(PendingTurn {
                observed_misses_after: Some(crate::facets::observation_misses_after(
                    &facet_state,
                    &performed,
                    self.prompts.director.facet_compensation_cap,
                )?),
                performed_directions: performed,
                turn_id: Uuid::now_v7().to_string(),
                request_id: request_id.to_owned(),
                session_id: context.session.id.clone(),
                parent_turn_id,
                turn_sequence,
                user_input: input.to_owned(),
                end_time,
                result: final_result,
                usage,
                attempt_id: attempt_id.to_owned(),
                writer_model: self.writer.model_name().to_owned(),
                writer_response: final_writer_response,
                context_revision: context.session.context_revision,
                director_decisions,
            })
            .await?;
        if let Err(error) = self.corrector.sync_committed_attempt(attempt_id).await {
            tracing::warn!(%attempt_id, %error, "deferred Codex canonical marker sync");
        }
        Ok(completed)
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    async fn plan_facet(
        &self,
        context: &ContextDraft,
        input: &str,
        request: &str,
        attempt: &str,
        state: &std::collections::BTreeMap<String, u32>,
        feedback: Option<&str>,
        round: usize,
        stage_index: &mut u32,
        usage: &mut Vec<Usage>,
    ) -> Result<Option<DirectorDecision>> {
        let mut text = format!(
            "{}\n{}\n## 当前时间\n{}\n## 本轮用户输入\n{}\n## 全人物方向目录\n{}",
            context_cache_prefix(context),
            anchored_transcript_input(context, context.transcript.len()),
            context.current_time,
            input,
            serde_json::to_string(&crate::facets::catalog())?
        );
        if let Some(feedback) = feedback {
            text.push_str("\n## 被否决的计划反馈（不得照抄为事实；只修人物侧面）\n");
            text.push_str(feedback);
        }
        let player = if context.session.player_character.is_empty() {
            "嘉祥"
        } else {
            &context.session.player_character
        };
        text.push_str("\n## 当前玩家角色\n");
        text.push_str(player);
        text.push('\n');
        let mut routing = self
            .writer
            .plan_interaction(&self.prompts.director.interaction_instructions, &text)
            .await?;
        self.record_model_stage(
            attempt,
            stage_index,
            &format!("director_interaction_{round}"),
            "gemini",
            self.writer.model_name(),
            &routing,
        )
        .await?;
        usage.push(routing.usage.clone());
        routing.value.validate(player)?;
        let Some(interaction) = crate::interactions::select(routing.value) else {
            tracing::info!(attempt_id = %attempt, plan_round = round, "director interaction no opportunity");
            return Ok(None);
        };
        tracing::info!(attempt_id = %attempt, plan_round = round, focus = %interaction.plan.focus_character,
            mode = ?interaction.plan.mode, kind = ?interaction.selected.kind, targets = ?interaction.selected.targets,
            kind_roll = ?interaction.kind_roll, target_roll = ?interaction.target_roll,
            "director interaction selected");
        self.record_stage(
            attempt,
            stage_index,
            &format!("director_interaction_roll_{round}"),
            "local",
            "local_rng",
            &serde_json::to_string(&interaction)?,
            Usage::ZERO,
            ModelMetrics::default(),
        )
        .await?;
        text.push_str("\n## Runtime 已锁定互动指向（不得重选；未选候选不是事实）\n");
        text.push_str(&serde_json::to_string(&interaction.packet())?);
        let mut out = self
            .writer
            .plan_facets(&self.prompts.director.facet_instructions, &text)
            .await?;
        self.record_model_stage(
            attempt,
            stage_index,
            &format!("director_facets_{round}"),
            "gemini",
            self.writer.model_name(),
            &out,
        )
        .await?;
        usage.push(out.usage.clone());
        out.value.validate()?;
        if out.value.status == crate::facets::FacetStatus::Ready
            && out.value.focus_character != interaction.plan.focus_character
        {
            return Err(Error::InvalidModelOutput(
                "facet planner changed locked interaction focus".into(),
            ));
        }
        let mut decision = crate::facets::roll(
            out.value,
            state,
            self.prompts.director.facet_compensation_cap,
            &context.session.id,
            request,
            attempt,
        );
        if let Some(d) = &mut decision {
            d.result
                .social_metadata
                .as_mut()
                .and_then(|m| m.facet.as_mut())
                .expect("facet decision has metadata")
                .interaction = Some(interaction);
        }
        if let Some(d) = &decision {
            let m = crate::facets::metadata(d).unwrap();
            tracing::info!(attempt_id = %attempt, plan_round = round, focus = %m.plan.focus_character,
                selected = %m.selected.id, goal = %m.selected.goal, need_stance = %m.selected.need_stance,
                other_stance = %m.selected.other_stance, action = %m.selected.action,
                weights = ?m.weights, raw_roll = m.raw_roll, total_weight = m.total_weight,
                duration_ms = out.metrics.duration_ms, input_tokens = out.usage.input_tokens,
                output_tokens = out.usage.output_tokens, "director facet resolved");
            self.record_stage(
                attempt,
                stage_index,
                &format!("director_facet_roll_{round}"),
                "local",
                "local_rng",
                &serde_json::to_string(d)?,
                Usage::ZERO,
                ModelMetrics::default(),
            )
            .await?;
        } else {
            tracing::info!(attempt_id = %attempt, plan_round = round, duration_ms = out.metrics.duration_ms,
                "director facet no opportunity");
        }
        Ok(decision)
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_audits(
        &self,
        context: &ContextDraft,
        attempt_id: &str,
        request_id: &str,
        cache_key: &str,
        cache_prefix: &str,
        anchored_history: &str,
        recent_history: &str,
        full_shared: &str,
        recent_shared: &str,
        facet_shared: &str,
        plan_round: usize,
        stage_index: &mut u32,
        usage: &mut Vec<Usage>,
    ) -> Result<(Vec<ModelOutput<AuditResult>>, u64)> {
        let started_at = Instant::now();
        let requests = self.prompts.corrector.audits.iter().map(|prompt| {
            let local = prompt.name == "director_fulfillment";
            let history = if local {
                ""
            } else if prompt.full_context {
                anchored_history
            } else {
                recent_history
            };
            let shared = if local {
                facet_shared
            } else if prompt.full_context {
                full_shared
            } else {
                recent_shared
            };
            let input = audit_input(&prompt.question);
            async move {
                let mut scope = corrector_scope(
                    context,
                    attempt_id,
                    request_id,
                    &format!("audit:{}:plan{plan_round}", prompt.name),
                    prompt.full_context,
                    cache_key,
                    &prompt.question,
                );
                if local {
                    scope.authoritative_turn_ids.clear();
                    scope.config_fingerprint.push_str(attempt_id);
                }
                self.corrector
                    .audit_scoped(
                        scope,
                        if local { "" } else { cache_prefix },
                        history,
                        shared,
                        &input,
                        cache_key,
                    )
                    .await
            }
        });
        let results = join_all(requests).await;
        let parallel_wall_ms = elapsed_ms(started_at);
        let mut outputs = Vec::with_capacity(self.prompts.corrector.audits.len());
        let mut first_error = None;
        for (index, result) in results.into_iter().enumerate() {
            match result {
                Ok(audit) => {
                    let base = &self.prompts.corrector.audits[index].name;
                    let stage = if plan_round == 1 {
                        format!("audit_{base}")
                    } else {
                        format!("audit_{base}_plan{plan_round}")
                    };
                    self.record_model_stage(
                        attempt_id,
                        stage_index,
                        &stage,
                        self.corrector.backend_name(),
                        self.corrector.model_name(),
                        &audit,
                    )
                    .await?;
                    usage.push(audit.usage.clone());
                    tracing::info!(
                        attempt_id = %attempt_id,
                        audit = %base,
                        plan_round,
                        duration_ms = audit.metrics.duration_ms,
                        requires_revision = audit.value.requires_revision,
                        director_rejections = audit.value.director_rejections.len(),
                        input_tokens = audit.usage.input_tokens,
                        cached_input_tokens = audit.usage.cached_input_tokens,
                        output_tokens = audit.usage.output_tokens,
                        "corrector audit completed"
                    );
                    outputs.push(audit);
                }
                Err(error) if first_error.is_none() => first_error = Some(error),
                Err(_) => {}
            }
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        Ok((outputs, parallel_wall_ms))
    }

    #[allow(clippy::too_many_lines)]
    async fn ensure_writer_cache(
        &self,
        context: &ContextDraft,
    ) -> Result<(Option<WriterCache>, usize, Option<String>, String)> {
        let fingerprint = cache_fingerprint(context, &self.prompts.writer.instructions);
        let root_session_id = self.storage.root_session_id(&context.session.id).await?;
        let existing = self
            .storage
            .latest_compatible_writer_cache(
                &root_session_id,
                context.session.last_turn_id.as_deref(),
                self.writer.model_name(),
                &fingerprint,
            )
            .await?;
        if let Some(mut cache) = existing {
            let anchor_index = match &cache.anchor_turn_id {
                None => Some(0),
                Some(anchor) => context
                    .transcript
                    .iter()
                    .position(|entry| &entry.turn.id == anchor)
                    .map(|index| index + 1),
            };
            if let Some(anchor_index) = anchor_index
                && !cache_expired(&cache.expires_at)?
            {
                let tail = self.writer_history(context, anchor_index).await?;
                let serialized_tail = serde_json::to_string(&tail)?;
                let estimate = estimate_tokens(&serialized_tail);
                let tail_fits = if estimate < CACHE_ESTIMATE_CHECK_THRESHOLD {
                    true
                } else {
                    match self.writer.count_tokens(&tail).await {
                        Ok(tokens) => tokens < CACHE_TAIL_TOKEN_THRESHOLD,
                        Err(error) => {
                            tracing::warn!(
                                error = %error,
                                "Gemini token count unavailable; attempting a fresh cache"
                            );
                            false
                        }
                    }
                };
                if tail_fits {
                    if cache_needs_renewal(&cache.expires_at)? {
                        match self
                            .writer
                            .renew_cache(&cache.cache_name, CACHE_TTL_SECONDS)
                            .await
                        {
                            Ok(renewed) => {
                                cache.expires_at = renewed.expires_at;
                                cache.cached_tokens = renewed.cached_tokens;
                                self.storage.update_writer_cache(cache.clone()).await?;
                                return Ok((
                                    Some(cache.clone()),
                                    anchor_index,
                                    Some("cache_renew".into()),
                                    serde_json::to_string_pretty(&cache)?,
                                ));
                            }
                            Err(error) => {
                                tracing::warn!(
                                    error = %error,
                                    cache_name = %cache.cache_name,
                                    "Gemini cache renewal unavailable; using the current unexpired cache"
                                );
                                let detail = serde_json::to_string_pretty(&serde_json::json!({
                                    "mode": "explicit",
                                    "cache_name": cache.cache_name,
                                    "reason": error.to_string(),
                                }))?;
                                return Ok((
                                    Some(cache),
                                    anchor_index,
                                    Some("cache_renew_failed".into()),
                                    detail,
                                ));
                            }
                        }
                    }
                    return Ok((Some(cache), anchor_index, None, String::new()));
                }
            }
        }
        match self.create_writer_cache(context, &fingerprint).await {
            Ok((cache, anchor_index, event)) => Ok((
                Some(cache.clone()),
                anchor_index,
                event,
                serde_json::to_string_pretty(&cache)?,
            )),
            Err(error) if cache_provider_failure(&error) => {
                let anchor_index = 0;
                tracing::warn!(
                    error = %error,
                    anchor_index,
                    "Gemini explicit cache unavailable; using inline Writer context"
                );
                Ok((
                    None,
                    anchor_index,
                    Some("cache_fallback".into()),
                    serde_json::to_string_pretty(&serde_json::json!({
                        "mode": "inline",
                        "reason": error.to_string(),
                    }))?,
                ))
            }
            Err(error) => Err(error),
        }
    }

    async fn create_writer_cache(
        &self,
        context: &ContextDraft,
        fingerprint: &str,
    ) -> Result<(WriterCache, usize, Option<String>)> {
        let anchor_index = context.transcript.len();
        let contents = writer_cache_contents(
            writer_context_cache_prefix(context),
            self.writer_history(context, 0).await?,
        );
        let created = self
            .writer
            .create_cache(
                &self.prompts.writer.instructions,
                &contents,
                &format!("nekos-{}", context.session.id),
                CACHE_TTL_SECONDS,
            )
            .await?;
        let cache = WriterCache {
            session_id: context.session.id.clone(),
            model: self.writer.model_name().to_owned(),
            fingerprint: fingerprint.to_owned(),
            anchor_turn_id: context.transcript.last().map(|entry| entry.turn.id.clone()),
            cache_name: created.name,
            expires_at: created.expires_at,
            cached_tokens: created.cached_tokens,
        };
        self.storage.save_writer_cache(cache.clone()).await?;
        Ok((cache, anchor_index, Some("cache_create".into())))
    }

    async fn writer_history(
        &self,
        context: &ContextDraft,
        after: usize,
    ) -> Result<Vec<WriterContent>> {
        let mut history = Vec::with_capacity(
            context
                .transcript
                .len()
                .saturating_sub(after)
                .saturating_mul(2),
        );
        for entry in &context.transcript[after..] {
            history.push(WriterContent::user_text(format!(
                "## 已提交回合\n\n### 用户输入\n\n{}\n\n### 回合结束时间\n\n{}",
                entry.turn.user_input, entry.turn.end_time
            )));
            let response = self
                .storage
                .writer_response(&entry.turn.id, self.writer.model_name())
                .await?
                .unwrap_or_else(|| WriterContent::model_text(entry.narrative.clone()));
            history.push(if self.prompts.writer.replay_thought_signatures {
                response
            } else {
                response.without_thought_signatures()
            });
        }
        Ok(history)
    }

    async fn record_model_stage<T: serde::Serialize>(
        &self,
        attempt_id: &str,
        stage_index: &mut u32,
        stage: &str,
        provider: &str,
        model: &str,
        output: &ModelOutput<T>,
    ) -> Result<()> {
        self.record_stage(
            attempt_id,
            stage_index,
            stage,
            provider,
            model,
            &serde_json::to_string_pretty(&output.value)?,
            output.usage.clone(),
            output.metrics,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn record_stage(
        &self,
        attempt_id: &str,
        stage_index: &mut u32,
        stage: &str,
        provider: &str,
        model: &str,
        output: &str,
        usage: Usage,
        metrics: ModelMetrics,
    ) -> Result<()> {
        self.storage
            .record_stage(GenerationStage {
                attempt_id: attempt_id.to_owned(),
                stage_index: *stage_index,
                stage: stage.to_owned(),
                provider: provider.to_owned(),
                model: model.to_owned(),
                output: output.to_owned(),
                usage: usage.clone(),
                duration_ms: metrics.duration_ms,
                request_attempts: metrics.request_attempts,
                retry_wait_ms: metrics.retry_wait_ms,
            })
            .await?;
        tracing::debug!(
            attempt_id = %attempt_id,
            stage_index = *stage_index,
            stage,
            provider,
            model,
            input_tokens = usage.input_tokens,
            cached_input_tokens = usage.cached_input_tokens,
            output_tokens = usage.output_tokens,
            visible_output_tokens = usage.visible_output_tokens,
            reasoning_tokens = usage.reasoning_tokens,
            total_tokens = usage.total_tokens,
            duration_ms = metrics.duration_ms,
            request_attempts = metrics.request_attempts,
            retry_wait_ms = metrics.retry_wait_ms,
            "generation stage persisted"
        );
        *stage_index += 1;
        Ok(())
    }

    async fn resolve_option(&self, session_id: &str, input: &str) -> Result<String> {
        let trimmed = input.trim();
        let Ok(number) = trimmed.parse::<usize>() else {
            return Ok(input.to_owned());
        };
        if number == 0 {
            return Ok(input.to_owned());
        }
        let options = self.storage.last_options(session_id).await?;
        Ok(options
            .get(number - 1)
            .map_or_else(|| input.to_owned(), |option| option.input.clone()))
    }

    pub fn storage(&self) -> &Storage {
        &self.storage
    }
}

fn writer_response<T: serde::Serialize>(
    output: &ModelOutput<T>,
    replay_thought_signatures: bool,
) -> Result<WriterContent> {
    let response = match &output.response {
        Some(response) => response.clone(),
        None => WriterContent::model_text(serde_json::to_string(&output.value)?),
    };
    Ok(if replay_thought_signatures {
        response
    } else {
        response.without_thought_signatures()
    })
}

fn cache_fingerprint(context: &ContextDraft, instructions: &str) -> String {
    let mut hash = Sha256::new();
    // Bump whenever cached-content role/layout semantics change so an unexpired cache created by
    // an older binary cannot be reused under the new interpretation.
    hash.update(b"writer-cache-format-v2\0");
    for value in [
        instructions,
        &context.session.player_character,
        &context.character_canon,
        &context.scene_context,
    ] {
        hash.update(value.as_bytes());
        hash.update([0]);
    }
    let objective_facts = context
        .director_facts
        .iter()
        .filter(|fact| fact.social_metadata.is_none())
        .collect::<Vec<_>>();
    if let Ok(facts) = serde_json::to_vec(&objective_facts) {
        hash.update(facts);
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
}

fn writer_cache_contents(
    context_prefix: String,
    mut history: Vec<WriterContent>,
) -> Vec<WriterContent> {
    if let Some(first) = history.first_mut()
        && first.role == "user"
        && let Some(text) = first
            .parts
            .first_mut()
            .and_then(|part| part.get_mut("text"))
        && let Some(turn_text) = text.as_str()
    {
        *text = serde_json::Value::String(format!("{context_prefix}\n\n{turn_text}"));
    } else {
        history.insert(0, WriterContent::user_text(context_prefix));
    }
    history
}

fn corrector_cache_key(
    root_session_id: &str,
    model: &str,
    instructions: &str,
    context: &ContextDraft,
) -> String {
    let mut hash = Sha256::new();
    for value in [
        "nekos-corrector-cache-v1",
        root_session_id,
        model,
        instructions,
        &context.session.player_character,
        &context.character_canon,
        &context.scene_context,
    ] {
        hash.update(value.as_bytes());
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
}

fn estimate_tokens(text: &str) -> u64 {
    let mut cjk = 0_u64;
    let mut other = 0_u64;
    for character in text.chars() {
        let code = u32::from(character);
        if (0x3400..=0x9fff).contains(&code)
            || (0x3040..=0x30ff).contains(&code)
            || (0xac00..=0xd7af).contains(&code)
        {
            cjk += 1;
        } else {
            other += 1;
        }
    }
    cjk + other.div_ceil(4)
}

fn roll_contingency_nodes(
    session_id: &str,
    request_id: &str,
    attempt_id: &str,
    nodes: Vec<crate::runtime_types::ContingencyNode>,
) -> Result<Vec<DirectorDecision>> {
    let mut selected = HashMap::<String, Vec<String>>::new();
    let mut decisions = Vec::new();
    for node in nodes {
        let enabled = node.depends_on.iter().all(|dependency| {
            selected.get(&dependency.node_id).is_some_and(|actual| {
                actual
                    .iter()
                    .any(|id| dependency.selected_option_ids.contains(id))
            })
        });
        if !enabled {
            continue;
        }
        let lane_request = format!("{request_id}#director:contingency:{}", node.id);
        let decision = roll_director_result(session_id, &lane_request, attempt_id, node.result)?;
        let ids = decision
            .selected_option_id
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect();
        selected.insert(node.id, ids);
        decisions.push(decision);
    }
    Ok(decisions)
}

#[cfg(test)] // Legacy sampler retained only for compatibility regression tests.
fn roll_social_proposal(
    session_id: &str,
    request_id: &str,
    attempt_id: &str,
    proposal: SocialProposal,
    hazard_misses: u32,
    config: &crate::prompt_config::DirectorPrompt,
) -> Result<DirectorDecision> {
    let decision_id = Uuid::now_v7().to_string();
    let mut trace = Vec::new();
    let mut selected = match proposal.status {
        SocialProposalStatus::NoOpportunity => None,
        SocialProposalStatus::AdoptWriter => proposal.observed_beat.cloned(),
        SocialProposalStatus::Propose => {
            let hazard_index = usize::try_from(hazard_misses)
                .unwrap_or(usize::MAX)
                .min(config.social_hazard.len() - 1);
            let probability = config.social_hazard[hazard_index];
            let raw = rand::rng().random_range(0..100_u32);
            trace.push(DirectorRollStep {
                stage: "activation".into(),
                available: vec!["activate".into(), "skip".into()],
                weights: vec![probability, 100 - probability],
                raw_roll: raw,
                selected: if raw < probability {
                    "activate"
                } else {
                    "skip"
                }
                .into(),
            });
            if raw >= probability {
                None
            } else {
                Some(select_social_candidate(
                    &proposal.candidates,
                    config,
                    &mut trace,
                )?)
            }
        }
    };
    if let Some(beat) = &mut selected
        && beat.thread_action == SocialThreadAction::Open
    {
        beat.thread_id.clone_from(&decision_id);
    }
    let hazard_after = match proposal.status {
        SocialProposalStatus::NoOpportunity => hazard_misses,
        SocialProposalStatus::AdoptWriter => 0,
        SocialProposalStatus::Propose if selected.is_some() => 0,
        SocialProposalStatus::Propose => hazard_misses.saturating_add(1),
    };
    let selected_fact = selected.as_ref().map(|beat| beat.fact.clone());
    let selected_option_id = selected.as_ref().map(|beat| beat.id.clone());
    let material = selected.is_some();
    let result = DirectorResult {
        outcome: if material {
            DirectorOutcome::Roll
        } else {
            DirectorOutcome::NoRoll
        },
        kind: DirectorKind::RelationshipInitiative,
        resolution: DirectorResolution::None,
        question: "本轮是否形成或推进一个具体社会动作？".into(),
        surface_fact: String::new(),
        reveal_condition: if material {
            "immediate".into()
        } else {
            String::new()
        },
        visibility: if material {
            DirectorVisibility::PublicImmediately
        } else {
            DirectorVisibility::None
        },
        known_by: Vec::new(),
        policy_basis: selected
            .as_ref()
            .map_or_else(Vec::new, |beat| beat.character_basis.clone()),
        reason: proposal.reason,
        options: Vec::new(),
        permutation_items: Vec::new(),
        permutation_length: 0,
        social_metadata: Some(SocialDecisionMetadata {
            facet: None,
            proposal_status: proposal.status,
            selected_beat: selected,
            roll_trace: trace,
            hazard_before: hazard_misses,
            hazard_after,
        }),
    };
    Ok(DirectorDecision {
        id: decision_id,
        session_id: session_id.to_owned(),
        request_id: director_lane_request_id(request_id, "social"),
        attempt_id: attempt_id.to_owned(),
        linked_turn_id: None,
        result,
        raw_roll: None,
        selected_option_id,
        selected_fact,
    })
}

#[cfg(test)]
fn select_social_candidate(
    candidates: &[SocialBeat],
    config: &crate::prompt_config::DirectorPrompt,
    trace: &mut Vec<DirectorRollStep>,
) -> Result<SocialBeat> {
    let has_continue = candidates.iter().any(|beat| {
        matches!(
            beat.thread_action,
            SocialThreadAction::Advance
                | SocialThreadAction::Modify
                | SocialThreadAction::Resolve
                | SocialThreadAction::Withdraw
        )
    });
    let has_new = candidates.iter().any(|beat| {
        matches!(
            beat.thread_action,
            SocialThreadAction::None | SocialThreadAction::Open
        )
    });
    let mode = choose_named(
        "mode",
        [
            ("continue", config.continue_weight, has_continue),
            ("new", config.new_weight, has_new),
        ],
        trace,
    )?;
    let mut pool = candidates
        .iter()
        .filter(|beat| {
            let is_continue = matches!(
                beat.thread_action,
                SocialThreadAction::Advance
                    | SocialThreadAction::Modify
                    | SocialThreadAction::Resolve
                    | SocialThreadAction::Withdraw
            );
            (mode == "continue") == is_continue
        })
        .cloned()
        .collect::<Vec<_>>();
    if mode == "new" {
        let edge = choose_named(
            "edge",
            [
                (
                    "player_npc",
                    config.player_npc_weight,
                    pool.iter()
                        .any(|beat| beat.edge_kind == SocialEdgeKind::PlayerNpc),
                ),
                (
                    "npc_npc",
                    config.npc_npc_weight,
                    pool.iter()
                        .any(|beat| beat.edge_kind == SocialEdgeKind::NpcNpc),
                ),
                (
                    "group",
                    config.group_weight,
                    pool.iter()
                        .any(|beat| beat.edge_kind == SocialEdgeKind::Group),
                ),
            ],
            trace,
        )?;
        pool.retain(|beat| social_edge_name(beat.edge_kind) == edge);
    }
    let novelty = choose_named(
        "novelty",
        [
            (
                "everyday",
                config.everyday_weight,
                pool.iter()
                    .any(|beat| beat.novelty == SocialNovelty::Everyday),
            ),
            (
                "character_revealing",
                config.character_revealing_weight,
                pool.iter()
                    .any(|beat| beat.novelty == SocialNovelty::CharacterRevealing),
            ),
            (
                "escalation",
                config.escalation_weight,
                pool.iter()
                    .any(|beat| beat.novelty == SocialNovelty::Escalation),
            ),
        ],
        trace,
    )?;
    pool.retain(|beat| social_novelty_name(beat.novelty) == novelty);
    let raw = rand::rng().random_range(0..pool.len());
    let selected = pool[raw].clone();
    trace.push(DirectorRollStep {
        stage: "candidate".into(),
        available: pool.iter().map(|beat| beat.id.clone()).collect(),
        weights: vec![1; pool.len()],
        raw_roll: u32::try_from(raw).unwrap_or(u32::MAX),
        selected: selected.id.clone(),
    });
    Ok(selected)
}

#[cfg(test)]
fn choose_named<const N: usize>(
    stage: &str,
    choices: [(&str, u32, bool); N],
    trace: &mut Vec<DirectorRollStep>,
) -> Result<String> {
    let available = choices
        .into_iter()
        .filter(|(_, weight, enabled)| *enabled && *weight > 0)
        .collect::<Vec<_>>();
    let total = available.iter().map(|(_, weight, _)| *weight).sum::<u32>();
    if total == 0 {
        return Err(Error::InvalidModelOutput(format!(
            "social selection stage {stage} has no eligible candidates"
        )));
    }
    let raw = rand::rng().random_range(0..total);
    let mut boundary = 0;
    let selected = available
        .iter()
        .find_map(|(name, weight, _)| {
            boundary += *weight;
            (raw < boundary).then_some((*name).to_owned())
        })
        .expect("positive weights cover the sampled range");
    trace.push(DirectorRollStep {
        stage: stage.into(),
        available: available
            .iter()
            .map(|(name, _, _)| (*name).into())
            .collect(),
        weights: available.iter().map(|(_, weight, _)| *weight).collect(),
        raw_roll: raw,
        selected: selected.clone(),
    });
    Ok(selected)
}

#[cfg(test)]
const fn social_edge_name(value: SocialEdgeKind) -> &'static str {
    match value {
        SocialEdgeKind::PlayerNpc => "player_npc",
        SocialEdgeKind::NpcNpc => "npc_npc",
        SocialEdgeKind::Group => "group",
    }
}

#[cfg(test)]
const fn social_novelty_name(value: SocialNovelty) -> &'static str {
    match value {
        SocialNovelty::Everyday => "everyday",
        SocialNovelty::CharacterRevealing => "character_revealing",
        SocialNovelty::Escalation => "escalation",
    }
}

fn director_requires_injection(decision: &DirectorDecision) -> bool {
    if crate::facets::metadata(decision).is_some() {
        return false;
    }
    if decision.selected_fact.is_none() {
        return false;
    }
    decision
        .result
        .social_metadata
        .as_ref()
        .is_none_or(|metadata| metadata.proposal_status != SocialProposalStatus::AdoptWriter)
}

fn roll_director_result(
    session_id: &str,
    request_id: &str,
    attempt_id: &str,
    result: DirectorResult,
) -> Result<DirectorDecision> {
    if result.outcome == DirectorOutcome::NoRoll {
        return Ok(DirectorDecision {
            id: Uuid::now_v7().to_string(),
            session_id: session_id.to_owned(),
            request_id: request_id.to_owned(),
            attempt_id: attempt_id.to_owned(),
            linked_turn_id: None,
            result,
            raw_roll: None,
            selected_option_id: None,
            selected_fact: None,
        });
    }
    match result.resolution {
        DirectorResolution::WeightedChoice => {
            let raw_roll = rand::rng().random_range(0..100_u32);
            let mut boundary = 0_u32;
            let selected = result
                .options
                .iter()
                .find(|option| {
                    boundary += option.weight;
                    raw_roll < boundary
                })
                .ok_or_else(|| {
                    Error::InvalidModelOutput("director weights did not select an option".into())
                })?;
            let selected_fact =
                (!matches!(selected.id.as_str(), "no_new_intent" | "no_material_change"))
                    .then(|| selected.fact.clone());
            Ok(DirectorDecision {
                id: Uuid::now_v7().to_string(),
                session_id: session_id.to_owned(),
                request_id: request_id.to_owned(),
                attempt_id: attempt_id.to_owned(),
                linked_turn_id: None,
                raw_roll: Some(raw_roll),
                selected_option_id: Some(selected.id.clone()),
                selected_fact,
                result,
            })
        }
        DirectorResolution::UniformPermutation => {
            let mut items = result.permutation_items.clone();
            items.shuffle(&mut rand::rng());
            items.truncate(usize::try_from(result.permutation_length).unwrap_or(items.len()));
            let selected_option_id = items
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>()
                .join(",");
            let selected_fact = items
                .iter()
                .enumerate()
                .map(|(index, item)| format!("{}. {}", index + 1, item.fact))
                .collect::<Vec<_>>()
                .join("；");
            Ok(DirectorDecision {
                id: Uuid::now_v7().to_string(),
                session_id: session_id.to_owned(),
                request_id: request_id.to_owned(),
                attempt_id: attempt_id.to_owned(),
                linked_turn_id: None,
                raw_roll: None,
                selected_option_id: Some(selected_option_id),
                selected_fact: Some(selected_fact),
                result,
            })
        }
        DirectorResolution::None => Err(Error::InvalidModelOutput(
            "director roll used resolution=none".into(),
        )),
    }
}

#[cfg(test)]
fn director_lane_request_id(request_id: &str, lane: &str) -> String {
    format!("{request_id}#director:{lane}")
}

fn cache_provider_failure(error: &Error) -> bool {
    matches!(
        error,
        Error::Http(_)
            | Error::Json(_)
            | Error::Refusal(_)
            | Error::Incomplete(_)
            | Error::InvalidModelOutput(_)
            | Error::Api { .. }
    )
}

fn elapsed_ms(started_at: Instant) -> u64 {
    u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn cache_expired(expires_at: &str) -> Result<bool> {
    let expiry = OffsetDateTime::parse(expires_at, &Rfc3339)
        .map_err(|error| Error::InvalidModelOutput(format!("invalid cache expiry: {error}")))?;
    Ok(expiry <= OffsetDateTime::now_utc())
}

fn cache_needs_renewal(expires_at: &str) -> Result<bool> {
    let expiry = OffsetDateTime::parse(expires_at, &Rfc3339)
        .map_err(|error| Error::InvalidModelOutput(format!("invalid cache expiry: {error}")))?;
    Ok(expiry <= OffsetDateTime::now_utc() + Duration::minutes(CACHE_RENEW_BEFORE_MINUTES))
}

fn advance_time(current: &str, elapsed_minutes: u32) -> Result<String> {
    let current = OffsetDateTime::parse(current, &Rfc3339)
        .map_err(|error| Error::InvalidWorldTime(error.to_string()))?;
    current
        .checked_add(Duration::minutes(i64::from(elapsed_minutes)))
        .ok_or_else(|| Error::InvalidWorldTime("elapsed time overflows RFC 3339 range".into()))?
        .format(&Rfc3339)
        .map_err(|error| Error::InvalidWorldTime(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::{
        advance_time, cache_fingerprint, corrector_cache_key, director_requires_injection,
        estimate_tokens, roll_director_result, roll_social_proposal, writer_cache_contents,
    };
    use crate::model_input::writer_context_cache_prefix;
    use crate::prompt_config::DirectorPrompt;
    use crate::runtime_types::{
        ContextDraft, DirectorFact, DirectorKind, DirectorOutcome, DirectorPermutationItem,
        DirectorResolution, DirectorResult, DirectorVisibility, NullableSocialBeat, Session,
        SocialBeat, SocialDecisionMetadata, SocialEdgeKind, SocialNovelty, SocialProposal,
        SocialProposalStatus, SocialShape, SocialThreadAction, WriterContent,
    };

    fn cache_context(session_id: &str) -> ContextDraft {
        ContextDraft {
            session: Session {
                id: session_id.into(),
                player_character: "嘉祥".into(),
                scene_id: Some("scene".into()),
                parent_session_id: None,
                parent_session_last_turn_id: None,
                last_turn_id: None,
                context_revision: 0,
            },
            current_time: "2026-09-03T12:00:00+09:00".into(),
            scene_context: "scene context".into(),
            transcript: Vec::new(),
            character_canon: "canon".into(),
            director_facts: Vec::new(),
        }
    }

    #[test]
    fn elapsed_minutes_advance_mechanically() {
        assert_eq!(
            advance_time("2026-09-03T12:59:00+09:00", 2).unwrap(),
            "2026-09-03T13:01:00+09:00"
        );
    }

    #[test]
    fn token_estimate_counts_cjk_more_densely_than_ascii() {
        assert_eq!(estimate_tokens("猫娘"), 2);
        assert_eq!(estimate_tokens("abcdefgh"), 2);
    }

    #[test]
    fn writer_cache_preserves_committed_user_and_model_roles() {
        let contents = writer_cache_contents(
            "固定背景".into(),
            vec![
                WriterContent::user_text("第一轮用户输入"),
                WriterContent::model_text("第一轮模型正文"),
            ],
        );
        assert_eq!(contents.len(), 2);
        assert_eq!(contents[0].role, "user");
        assert!(
            contents[0].parts[0]["text"]
                .as_str()
                .unwrap()
                .contains("固定背景\n\n第一轮用户输入")
        );
        assert_eq!(contents[1].role, "model");
        assert_eq!(contents[1].parts[0]["text"], "第一轮模型正文");
    }

    #[test]
    fn director_uniform_permutation_is_fixed_length_without_replacement() {
        let result = DirectorResult {
            outcome: DirectorOutcome::Roll,
            kind: DirectorKind::RandomMechanism,
            resolution: DirectorResolution::UniformPermutation,
            question: "抽签顺序是什么".into(),
            surface_fact: "三支签已经混合".into(),
            reveal_condition: "每抽一支揭晓下一项".into(),
            visibility: DirectorVisibility::Progressive,
            known_by: Vec::new(),
            policy_basis: Vec::new(),
            reason: "顺序必须一次固定".into(),
            options: Vec::new(),
            permutation_items: ["a", "b", "c"]
                .into_iter()
                .map(|id| DirectorPermutationItem {
                    id: id.into(),
                    fact: id.into(),
                })
                .collect(),
            permutation_length: 2,
            social_metadata: None,
        };

        let decision = roll_director_result("session", "request", "attempt", result).unwrap();
        let ids = decision.selected_option_id.unwrap();
        let ids = ids.split(',').collect::<Vec<_>>();
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);
        assert!(decision.selected_fact.unwrap().starts_with("1. "));
    }

    fn director_config_for_test() -> DirectorPrompt {
        DirectorPrompt {
            interaction_instructions: String::new(),
            facet_instructions: String::new(),
            facet_compensation_cap: 15,
            enabled: true,
            instructions: "director".into(),
            max_options: 10,
            max_contingency_nodes: 3,
            max_plan_attempts: 3,
            social_hazard: vec![100],
            continue_weight: 60,
            new_weight: 40,
            player_npc_weight: 45,
            npc_npc_weight: 40,
            group_weight: 15,
            everyday_weight: 55,
            character_revealing_weight: 35,
            escalation_weight: 10,
            pending_limit_per_character: 2,
        }
    }

    fn social_beat(id: &str, edge: SocialEdgeKind, novelty: SocialNovelty) -> SocialBeat {
        let targets = if edge == SocialEdgeKind::Group {
            vec!["香草".into(), "嘉祥".into()]
        } else {
            vec!["嘉祥".into()]
        };
        SocialBeat {
            id: id.into(),
            fact: format!("{id} 成为可见的社会动作"),
            initiators: vec!["巧克力".into()],
            targets,
            edge_kind: edge,
            novelty,
            shape: SocialShape::Moment,
            thread_action: SocialThreadAction::None,
            thread_id: String::new(),
            character_basis: vec!["当前共同活动中的稳定亲近倾向".into()],
        }
    }

    #[test]
    fn social_runtime_applies_edge_and_novelty_priors_independently() {
        let config = director_config_for_test();
        let edge_proposal = SocialProposal {
            status: SocialProposalStatus::Propose,
            reason: "三种关系边".into(),
            observed_beat: NullableSocialBeat::None,
            candidates: vec![
                social_beat("player", SocialEdgeKind::PlayerNpc, SocialNovelty::Everyday),
                social_beat("npc", SocialEdgeKind::NpcNpc, SocialNovelty::Everyday),
                social_beat("group", SocialEdgeKind::Group, SocialNovelty::Everyday),
            ],
        };
        let mut player = 0_u32;
        let mut npc = 0_u32;
        let mut group = 0_u32;
        let samples = 20_000_u32;
        for _ in 0..samples {
            let decision =
                roll_social_proposal("s", "r", "a", edge_proposal.clone(), 0, &config).unwrap();
            let beat = decision
                .result
                .social_metadata
                .unwrap()
                .selected_beat
                .unwrap();
            match beat.edge_kind {
                SocialEdgeKind::PlayerNpc => player += 1,
                SocialEdgeKind::NpcNpc => npc += 1,
                SocialEdgeKind::Group => group += 1,
            }
        }
        let close = |actual: u32, expected: f64| {
            ((f64::from(actual) / f64::from(samples)) - expected).abs() < 0.025
        };
        assert!(close(player, 0.45));
        assert!(close(npc, 0.40));
        assert!(close(group, 0.15));

        let novelty_proposal = SocialProposal {
            status: SocialProposalStatus::Propose,
            reason: "三种变化强度".into(),
            observed_beat: NullableSocialBeat::None,
            candidates: vec![
                social_beat("everyday", SocialEdgeKind::NpcNpc, SocialNovelty::Everyday),
                social_beat(
                    "revealing",
                    SocialEdgeKind::NpcNpc,
                    SocialNovelty::CharacterRevealing,
                ),
                social_beat(
                    "escalation",
                    SocialEdgeKind::NpcNpc,
                    SocialNovelty::Escalation,
                ),
            ],
        };
        let mut everyday = 0_u32;
        let mut revealing = 0_u32;
        let mut escalation = 0_u32;
        for _ in 0..samples {
            let decision =
                roll_social_proposal("s", "r", "a", novelty_proposal.clone(), 0, &config).unwrap();
            match decision
                .result
                .social_metadata
                .unwrap()
                .selected_beat
                .unwrap()
                .novelty
            {
                SocialNovelty::Everyday => everyday += 1,
                SocialNovelty::CharacterRevealing => revealing += 1,
                SocialNovelty::Escalation => escalation += 1,
            }
        }
        assert!(close(everyday, 0.55));
        assert!(close(revealing, 0.35));
        assert!(close(escalation, 0.10));
    }

    #[test]
    fn adopted_writer_social_beat_resets_hazard_without_forcing_injection() {
        let config = director_config_for_test();
        let proposal = SocialProposal {
            status: SocialProposalStatus::AdoptWriter,
            reason: "初稿已有有效动作".into(),
            observed_beat: NullableSocialBeat::Beat(social_beat(
                "adopted",
                SocialEdgeKind::NpcNpc,
                SocialNovelty::Everyday,
            )),
            candidates: Vec::new(),
        };
        let decision = roll_social_proposal("s", "r", "a", proposal, 3, &config).unwrap();
        let metadata = decision.result.social_metadata.as_ref().unwrap();
        assert_eq!(metadata.hazard_before, 3);
        assert_eq!(metadata.hazard_after, 0);
        assert!(!director_requires_injection(&decision));
    }

    #[test]
    fn social_records_do_not_invalidate_or_duplicate_writer_cache_state() {
        let mut context = cache_context("session");
        let before = cache_fingerprint(&context, "instructions");
        context.director_facts.push(DirectorFact {
            decision_id: "social-1".into(),
            turn_id: "turn-1".into(),
            kind: DirectorKind::RelationshipInitiative,
            question: "本轮社会动作".into(),
            fact: "这段事实已经出现在模型正文中，不应再次作为用户世界状态注入。".into(),
            visibility: DirectorVisibility::PublicImmediately,
            known_by: Vec::new(),
            reveal_condition: "immediate".into(),
            social_metadata: Some(SocialDecisionMetadata {
                facet: None,
                proposal_status: SocialProposalStatus::AdoptWriter,
                selected_beat: Some(social_beat(
                    "adopted",
                    SocialEdgeKind::NpcNpc,
                    SocialNovelty::Everyday,
                )),
                roll_trace: Vec::new(),
                hazard_before: 0,
                hazard_after: 0,
            }),
        });

        assert_eq!(before, cache_fingerprint(&context, "instructions"));
        assert!(!writer_context_cache_prefix(&context).contains("不应再次作为用户世界状态注入"));
    }

    #[test]
    fn corrector_cache_key_uses_root_family_not_leaf_session() {
        let first = cache_context("leaf-a");
        let second = cache_context("leaf-b");
        assert_eq!(
            corrector_cache_key("root", "model", "instructions", &first),
            corrector_cache_key("root", "model", "instructions", &second)
        );
        assert_ne!(
            corrector_cache_key("root", "model", "instructions", &first),
            corrector_cache_key("other-root", "model", "instructions", &first)
        );
        assert_ne!(
            corrector_cache_key("root", "model", "instructions", &first),
            corrector_cache_key("root", "model", "changed", &first)
        );
    }
}
