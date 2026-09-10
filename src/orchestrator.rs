use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

use crate::{
    Error, Result,
    model_client::{CorrectorClient, ModelOutput, WriterClient},
    model_input::{
        audit_input, corrector_context, repair_instructions, transcript_tail_text,
        verification_input, writer_cache_prefix, writer_revision_input, writer_tail,
    },
    prompt_config::PromptConfig,
    runtime_types::{
        CompletedTurn, ContextDraft, GenerationAttempt, GenerationStage, PendingTurn, Usage,
        WriterCache,
    },
    storage::Storage,
};

const CACHE_TTL_SECONDS: u64 = 3600;
const CACHE_RENEW_BEFORE_MINUTES: i64 = 15;
const CACHE_TAIL_TOKEN_THRESHOLD: u64 = 8192;
const CACHE_ESTIMATE_CHECK_THRESHOLD: u64 = 6144;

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
        if let Some(existing) = self.storage.completed_by_request(&request_id).await? {
            return Ok(existing);
        }
        let context = self.storage.load_context(session_id).await?;
        if context.session.player_character.trim().is_empty() {
            return Err(Error::MissingPlayerCharacter);
        }
        let attempt_id = Uuid::now_v7().to_string();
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
        let result = self
            .run_attempt(&context, &input, &request_id, &attempt_id)
            .await;
        if let Err(error) = &result
            && let Err(record_error) = self
                .storage
                .fail_attempt(&attempt_id, &error.to_string())
                .await
        {
            tracing::error!(%attempt_id, error = %record_error, "failed to persist generation failure");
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
        let (cache, anchor_index, cache_event) = self.ensure_writer_cache(context).await?;
        let mut stage_index = 0;
        if let Some(event) = cache_event {
            self.record_stage(
                attempt_id,
                &mut stage_index,
                &event,
                "gemini",
                self.writer.model_name(),
                &serde_json::to_string_pretty(&cache)?,
                Usage::ZERO,
            )
            .await?;
        }
        let draft_output = self
            .writer
            .write(
                &writer_tail(
                    context,
                    anchor_index,
                    input,
                    self.prompts.writer.options_enabled,
                ),
                &cache.cache_name,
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
        let mut usage = vec![draft_output.usage.clone()];
        let shared = corrector_context(context, input, &draft_output.value);
        let cache_key = format!("{}:corrector", context.session.id);

        let first = self
            .corrector
            .audit(
                &shared,
                &audit_input(&self.prompts.corrector.audits[0].question),
                &cache_key,
            )
            .await?;
        self.record_model_stage(
            attempt_id,
            &mut stage_index,
            &format!("audit_{}", self.prompts.corrector.audits[0].name),
            "openai",
            self.corrector.model_name(),
            &first,
        )
        .await?;
        usage.push(first.usage.clone());

        let second_input = audit_input(&self.prompts.corrector.audits[1].question);
        let third_input = audit_input(&self.prompts.corrector.audits[2].question);
        let fourth_input = audit_input(&self.prompts.corrector.audits[3].question);
        let (second, third, fourth) = tokio::join!(
            self.corrector.audit(&shared, &second_input, &cache_key),
            self.corrector.audit(&shared, &third_input, &cache_key),
            self.corrector.audit(&shared, &fourth_input, &cache_key),
        );
        let mut remaining = Vec::with_capacity(3);
        let mut audit_error = None;
        for (offset, result) in [second, third, fourth].into_iter().enumerate() {
            match result {
                Ok(audit) => {
                    self.record_model_stage(
                        attempt_id,
                        &mut stage_index,
                        &format!("audit_{}", self.prompts.corrector.audits[offset + 1].name),
                        "openai",
                        self.corrector.model_name(),
                        &audit,
                    )
                    .await?;
                    usage.push(audit.usage.clone());
                    remaining.push(audit);
                }
                Err(error) if audit_error.is_none() => audit_error = Some(error),
                Err(_) => {}
            }
        }
        if let Some(error) = audit_error {
            return Err(error);
        }

        let audits = [
            (&self.prompts.corrector.audits[0].name[..], &first.value),
            (
                &self.prompts.corrector.audits[1].name[..],
                &remaining[0].value,
            ),
            (
                &self.prompts.corrector.audits[2].name[..],
                &remaining[1].value,
            ),
            (
                &self.prompts.corrector.audits[3].name[..],
                &remaining[2].value,
            ),
        ];
        let needs_revision = audits.iter().any(|(_, audit)| audit.requires_revision);
        let final_result = if needs_revision {
            let repair = repair_instructions(&audits);
            let revised = self
                .writer
                .write(
                    &writer_revision_input(
                        context,
                        anchor_index,
                        input,
                        &draft_output.value,
                        &repair,
                        self.prompts.writer.options_enabled,
                    ),
                    &cache.cache_name,
                    self.prompts.writer.options_enabled,
                )
                .await?;
            revised.value.validate(
                self.prompts.writer.options_enabled,
                &context.session.player_character,
            )?;
            self.record_model_stage(
                attempt_id,
                &mut stage_index,
                "writer_revision",
                "gemini",
                self.writer.model_name(),
                &revised,
            )
            .await?;
            usage.push(revised.usage.clone());

            let verification = self
                .corrector
                .verify(
                    &shared,
                    &verification_input(
                        &self.prompts.corrector.verification,
                        &repair,
                        &revised.value,
                    ),
                    &cache_key,
                )
                .await?;
            self.record_model_stage(
                attempt_id,
                &mut stage_index,
                "verification",
                "openai",
                self.corrector.model_name(),
                &verification,
            )
            .await?;
            usage.push(verification.usage.clone());
            if !verification.value.passed {
                return Err(Error::InvalidModelOutput(format!(
                    "corrector verification failed: {}",
                    verification.value.review
                )));
            }
            revised.value
        } else {
            draft_output.value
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

    async fn ensure_writer_cache(
        &self,
        context: &ContextDraft,
    ) -> Result<(WriterCache, usize, Option<String>)> {
        let fingerprint = cache_fingerprint(context, &self.prompts.writer.instructions);
        let existing = self
            .storage
            .latest_writer_cache(&context.session.id, self.writer.model_name(), &fingerprint)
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
                if estimate < CACHE_ESTIMATE_CHECK_THRESHOLD
                    || self.writer.count_tokens(&tail).await? < CACHE_TAIL_TOKEN_THRESHOLD
                {
                    if cache_needs_renewal(&cache.expires_at)? {
                        let renewed = self
                            .writer
                            .renew_cache(&cache.cache_name, CACHE_TTL_SECONDS)
                            .await?;
                        cache.expires_at = renewed.expires_at;
                        cache.cached_tokens = renewed.cached_tokens;
                        self.storage.update_writer_cache(cache.clone()).await?;
                        return Ok((cache, anchor_index, Some("cache_renew".into())));
                    }
                    return Ok((cache, anchor_index, None));
                }
            }
        }
        self.create_writer_cache(context, &fingerprint).await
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
    ) -> Result<()> {
        self.storage
            .record_stage(GenerationStage {
                attempt_id: attempt_id.to_owned(),
                stage_index: *stage_index,
                stage: stage.to_owned(),
                provider: provider.to_owned(),
                model: model.to_owned(),
                output: output.to_owned(),
                usage,
            })
            .await?;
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
    use super::{advance_time, estimate_tokens};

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
}
