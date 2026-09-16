use futures::future::join_all;
use rand::{Rng as _, seq::SliceRandom as _};
use sha2::{Digest, Sha256};
use std::time::Instant;
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

use crate::{
    Error, Result,
    model_client::{CorrectorClient, ModelMetrics, ModelOutput, WriterClient},
    model_input::{
        anchored_transcript_input, audit_input, context_cache_prefix, corrector_candidate_input,
        corrector_shared_input, director_input, director_repair_instructions,
        recent_transcript_input, repair_instructions, transcript_tail_text, verification_input,
        verification_repair_instructions, writer_cache_prefix, writer_revision_input, writer_tail,
    },
    prompt_config::PromptConfig,
    runtime_types::{
        CompletedTurn, ContextDraft, DirectorDecision, DirectorOutcome, DirectorResolution,
        DirectorResult, GenerationAttempt, GenerationStage, PendingTurn, Usage, WriterCache,
    },
    storage::Storage,
};

const CACHE_TTL_SECONDS: u64 = 3600;
const CACHE_RENEW_BEFORE_MINUTES: i64 = 15;
const CACHE_TAIL_TOKEN_THRESHOLD: u64 = 8192;
const CACHE_ESTIMATE_CHECK_THRESHOLD: u64 = 6144;
const MAX_REVISION_ROUNDS: usize = 3;

pub struct Orchestrator<W, C> {
    storage: Storage,
    writer: W,
    corrector: C,
    prompts: PromptConfig,
}

impl<W: WriterClient, C: CorrectorClient> Orchestrator<W, C> {
    pub fn new(storage: Storage, writer: W, corrector: C, prompts: PromptConfig) -> Self {
        Self {
            storage,
            writer,
            corrector,
            prompts,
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
        let context = self.storage.load_context(session_id).await?;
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
        let draft_input = if cache_name.is_some() {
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
        let draft_output = self
            .writer
            .write(
                &self.prompts.writer.instructions,
                &draft_input,
                cache_name,
                self.prompts.writer.options_enabled,
            )
            .await?;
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
        let mut usage = vec![draft_output.usage.clone()];
        let corrector_cache_prefix = context_cache_prefix(context);
        let corrector_anchored_history = anchored_transcript_input(context, anchor_index);
        let root_session_id = self.storage.root_session_id(&context.session.id).await?;
        let cache_key = corrector_cache_key(
            &root_session_id,
            self.corrector.model_name(),
            &self.prompts.corrector.instructions,
            context,
        );
        let mut full_shared =
            corrector_shared_input(context, anchor_index, input, &draft_output.value);
        let director_decisions = if self.prompts.director.enabled {
            let contingency_request = director_lane_request_id(request_id, "contingency");
            let relationship_request =
                director_lane_request_id(request_id, "relationship_initiative");
            let legacy = self
                .storage
                .director_decision(&context.session.id, request_id)
                .await?;
            let contingency = self
                .storage
                .director_decision(&context.session.id, &contingency_request)
                .await?;
            let relationship = self
                .storage
                .director_decision(&context.session.id, &relationship_request)
                .await?;
            if let Some(existing) = legacy {
                self.record_stage(
                    attempt_id,
                    &mut stage_index,
                    "director_reuse",
                    "local",
                    "persisted",
                    &serde_json::to_string_pretty(&existing)?,
                    Usage::ZERO,
                    ModelMetrics::default(),
                )
                .await?;
                vec![existing]
            } else if let (Some(contingency), Some(relationship)) = (contingency, relationship) {
                let existing = vec![contingency, relationship];
                self.record_stage(
                    attempt_id,
                    &mut stage_index,
                    "director_reuse",
                    "local",
                    "persisted",
                    &serde_json::to_string_pretty(&existing)?,
                    Usage::ZERO,
                    ModelMetrics::default(),
                )
                .await?;
                existing
            } else {
                let mut director_output = self
                    .corrector
                    .direct(
                        &corrector_cache_prefix,
                        &corrector_anchored_history,
                        &full_shared,
                        &director_input(),
                        &format!("{}:director", context.session.id),
                    )
                    .await?;
                director_output.value = director_output.value.normalized();
                self.record_model_stage(
                    attempt_id,
                    &mut stage_index,
                    "director_plan",
                    "openai",
                    self.corrector.model_name(),
                    &director_output,
                )
                .await?;
                usage.push(director_output.usage.clone());
                director_output
                    .value
                    .validate(self.prompts.director.max_options)?;
                let proposed_contingency = roll_director_result(
                    &context.session.id,
                    &contingency_request,
                    attempt_id,
                    director_output.value.contingency,
                )?;
                let proposed_relationship = roll_director_result(
                    &context.session.id,
                    &relationship_request,
                    attempt_id,
                    director_output.value.relationship_initiative,
                )?;
                let stored = self
                    .storage
                    .save_or_get_director_decisions(vec![
                        proposed_contingency,
                        proposed_relationship,
                    ])
                    .await?;
                self.record_stage(
                    attempt_id,
                    &mut stage_index,
                    "director_roll",
                    "local",
                    "local_rng",
                    &serde_json::to_string_pretty(&stored)?,
                    Usage::ZERO,
                    ModelMetrics::default(),
                )
                .await?;
                stored
            }
        } else {
            Vec::new()
        };
        let current_director_constraint = director_decisions
            .iter()
            .map(director_repair_instructions)
            .filter(|instruction| !instruction.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        if !current_director_constraint.is_empty() {
            full_shared.push_str("\n\n");
            full_shared.push_str(&current_director_constraint);
        }
        let recent_history =
            recent_transcript_input(context, self.prompts.corrector.sliding_window_turns);
        let mut recent_shared = corrector_candidate_input(context, input, &draft_output.value);
        if !current_director_constraint.is_empty() {
            recent_shared.push_str("\n\n");
            recent_shared.push_str(&current_director_constraint);
        }
        let audits_started_at = Instant::now();
        let audit_requests = self.prompts.corrector.audits.iter().map(|prompt| {
            let cache_prefix = corrector_cache_prefix.as_str();
            let audit_cache_key = cache_key.as_str();
            let history = if prompt.full_context {
                corrector_anchored_history.as_str()
            } else {
                recent_history.as_str()
            };
            let shared_input = if prompt.full_context {
                full_shared.as_str()
            } else {
                recent_shared.as_str()
            };
            let input = audit_input(&prompt.question);
            async move {
                self.corrector
                    .audit(cache_prefix, history, shared_input, &input, audit_cache_key)
                    .await
            }
        });
        let audit_results = join_all(audit_requests).await;
        let parallel_wall_ms = elapsed_ms(audits_started_at);
        let mut audit_outputs = Vec::with_capacity(self.prompts.corrector.audits.len());
        let mut audit_error = None;
        for (index, result) in audit_results.into_iter().enumerate() {
            match result {
                Ok(audit) => {
                    self.record_model_stage(
                        attempt_id,
                        &mut stage_index,
                        &format!("audit_{}", self.prompts.corrector.audits[index].name),
                        "openai",
                        self.corrector.model_name(),
                        &audit,
                    )
                    .await?;
                    usage.push(audit.usage.clone());
                    tracing::debug!(
                        attempt_id = %attempt_id,
                        audit = %self.prompts.corrector.audits[index].name,
                        requires_revision = audit.value.requires_revision,
                        review = %audit.value.review,
                        "corrector audit result"
                    );
                    tracing::info!(
                        attempt_id = %attempt_id,
                        audit = %self.prompts.corrector.audits[index].name,
                        duration_ms = audit.metrics.duration_ms,
                        request_attempts = audit.metrics.request_attempts,
                        retry_wait_ms = audit.metrics.retry_wait_ms,
                        requires_revision = audit.value.requires_revision,
                        input_tokens = audit.usage.input_tokens,
                        cached_input_tokens = audit.usage.cached_input_tokens,
                        output_tokens = audit.usage.output_tokens,
                        visible_output_tokens = audit.usage.visible_output_tokens,
                        reasoning_tokens = audit.usage.reasoning_tokens,
                        "corrector audit completed"
                    );
                    audit_outputs.push(audit);
                }
                Err(error) if audit_error.is_none() => audit_error = Some(error),
                Err(_) => {}
            }
        }
        if let Some(error) = audit_error {
            return Err(error);
        }

        let audits = self
            .prompts
            .corrector
            .audits
            .iter()
            .zip(&audit_outputs)
            .map(|(prompt, output)| (&prompt.name[..], &output.value))
            .collect::<Vec<_>>();
        let audited_elapsed_minutes = audits
            .first()
            .and_then(|(_, audit)| audit.elapsed_minutes)
            .ok_or_else(|| {
                Error::InvalidModelOutput(
                    "continuity_reality audit did not return elapsed_minutes".into(),
                )
            })?;
        let needs_revision = audits.iter().any(|(_, audit)| audit.requires_revision)
            || director_decisions
                .iter()
                .any(|decision| decision.selected_fact.is_some());
        let revision_names = audits
            .iter()
            .filter_map(|(name, audit)| audit.requires_revision.then_some(*name))
            .collect::<Vec<_>>();
        tracing::info!(
            attempt_id = %attempt_id,
            duration_ms = elapsed_ms(audits_started_at),
            parallel_wall_ms,
            audited_elapsed_minutes,
            needs_revision,
            revisions = ?revision_names,
            "corrector audits completed"
        );
        let final_result = if needs_revision {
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
                let revised = self
                    .writer
                    .write(
                        &self.prompts.writer.instructions,
                        &if cache_name.is_some() {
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
                        },
                        cache_name,
                        self.prompts.writer.options_enabled,
                    )
                    .await?;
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

                let verification = self
                    .corrector
                    .verify(
                        &corrector_cache_prefix,
                        &corrector_anchored_history,
                        &full_shared,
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
                    "openai",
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
                    accepted = Some(revised);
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
            draft
        };

        let parent_turn_id = context.session.last_turn_id.clone();
        let turn_sequence = context
            .transcript
            .last()
            .map_or(1, |entry| entry.turn.turn_sequence + 1);
        let end_time = advance_time(&context.current_time, final_result.elapsed_minutes)?;
        self.storage
            .commit_turn(PendingTurn {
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
            })
            .await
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
                let tail = transcript_tail_text(&context.transcript[anchor_index..]);
                let estimate = estimate_tokens(&tail);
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
                let anchor_index = context.transcript.len();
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
        let prefix = writer_cache_prefix(context, anchor_index);
        let created = self
            .writer
            .create_cache(
                &self.prompts.writer.instructions,
                &prefix,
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

fn cache_fingerprint(context: &ContextDraft, instructions: &str) -> String {
    let mut hash = Sha256::new();
    for value in [
        instructions,
        &context.session.player_character,
        &context.character_canon,
        &context.scene_context,
    ] {
        hash.update(value.as_bytes());
        hash.update([0]);
    }
    if let Ok(facts) = serde_json::to_vec(&context.director_facts) {
        hash.update(facts);
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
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
    use super::{advance_time, corrector_cache_key, estimate_tokens, roll_director_result};
    use crate::runtime_types::{
        ContextDraft, DirectorKind, DirectorOutcome, DirectorPermutationItem, DirectorResolution,
        DirectorResult, DirectorVisibility, Session,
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
        };

        let decision = roll_director_result("session", "request", "attempt", result).unwrap();
        let ids = decision.selected_option_id.unwrap();
        let ids = ids.split(',').collect::<Vec<_>>();
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);
        assert!(decision.selected_fact.unwrap().starts_with("1. "));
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
