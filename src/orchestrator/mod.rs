//! Public turn lifecycle and the single gameplay commit boundary.
use crate::repository::Repository;
mod planning;
mod review;
mod trace;
use planning::{PlanningPipeline, PlanningPrompts};
use review::ReviewPipeline;
use trace::AttemptTrace;

use crate::{
    Error, Result,
    components::review::client::{CorrectorClient, WriterClient},
    contracts::persistence::GenerationAttempt,
    domain::turns::{CompletedTurn, ContextDraft, PendingTurn},
    prompt_config::PromptConfig,
    storage::Storage,
};
use std::{sync::Arc, time::Instant};
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

use crate::components::planning::PlannedWorld;

pub struct Orchestrator<W, C> {
    planner: Option<Arc<dyn crate::inference::types::StructuredClient>>,
    background_planner: Option<Arc<dyn crate::inference::types::StructuredClient>>,
    drama_assessment: Option<Arc<dyn crate::inference::types::StructuredClient>>,
    persona: Option<Arc<dyn crate::inference::types::StructuredClient>>,
    event_designer: Option<Arc<dyn crate::inference::types::StructuredClient>>,
    storage: Storage,
    writer: W,
    corrector: C,
    prompts: PromptConfig,
    drama: Option<crate::domain::drama::ValidatedDramaConfig>,
}

impl<W: WriterClient, C: CorrectorClient> Orchestrator<W, C> {
    pub fn new(
        storage: Storage,
        writer: W,
        corrector: C,
        mut prompts: PromptConfig,
    ) -> Result<Self> {
        let drama = prompts
            .drama_designer
            .take()
            .map(|config| {
                let planner = prompts.planner.as_ref().ok_or_else(|| {
                    Error::InvalidPromptConfig(
                        "drama configuration requires planner characters".into(),
                    )
                })?;
                config.into_validated(&planner.characters)
            })
            .transpose()?;
        Ok(Self {
            planner: None,
            background_planner: None,
            drama_assessment: None,
            persona: None,
            event_designer: None,
            storage,
            writer,
            corrector,
            prompts,
            drama,
        })
    }

    #[must_use]
    pub fn with_planner(
        mut self,
        planner: Arc<dyn crate::inference::types::StructuredClient>,
    ) -> Self {
        self.planner = Some(crate::inference::ManagedClient::bind(
            planner,
            self.storage.clone(),
        ));
        self
    }

    /// Override background authorship while retaining the recognition client.
    #[must_use]
    pub fn with_background_planner(
        mut self,
        client: Arc<dyn crate::inference::types::StructuredClient>,
    ) -> Self {
        self.background_planner = Some(crate::inference::ManagedClient::bind(
            client,
            self.storage.clone(),
        ));
        self
    }

    /// Override persona and event recognition, including their repairs and caches.
    #[must_use]
    pub fn with_drama_assessment(
        mut self,
        client: Arc<dyn crate::inference::types::StructuredClient>,
    ) -> Self {
        self.drama_assessment = Some(crate::inference::ManagedClient::bind(
            client,
            self.storage.clone(),
        ));
        self
    }

    /// Override persona recognition, its repairs and prepared-cache identity only.
    #[must_use]
    pub fn with_persona(
        mut self,
        client: Arc<dyn crate::inference::types::StructuredClient>,
    ) -> Self {
        self.persona = Some(crate::inference::ManagedClient::bind(
            client,
            self.storage.clone(),
        ));
        self
    }

    pub fn planner_enabled(&self) -> bool {
        self.prompts.planner.is_some()
    }

    #[must_use]
    pub fn with_event_designer(
        mut self,
        client: Arc<dyn crate::inference::types::StructuredClient>,
    ) -> Self {
        self.event_designer = Some(crate::inference::ManagedClient::bind(
            client,
            self.storage.clone(),
        ));
        self
    }

    #[allow(clippy::too_many_lines)]
    pub async fn run_turn(
        &self,
        session_id: &str,
        input: &str,
        request_id: Option<&str>,
    ) -> Result<CompletedTurn> {
        let input = self.resolve_option(session_id, input).await?;
        let request_id = request_id.map_or_else(|| Uuid::now_v7().to_string(), str::to_owned);
        if let Some(existing) = self
            .repository()
            .completed_by_request(session_id, &request_id)
            .await?
        {
            return Ok(existing);
        }
        let initial_context = self.repository().load_context(session_id).await?;
        if self.planner_enabled() {
            self.repository()
                .world_state(&initial_context.session)
                .await?;
            if self.planner.is_none() {
                return Err(Error::InvalidPromptConfig(
                    "planner is enabled but no client is configured".into(),
                ));
            }
        }
        let session_lease =
            crate::inference::attempt_lease(&self.inference_runtimes(), session_id).await;
        let _session_guard = if let Some(guard) = session_lease {
            if let Some(existing) = self
                .repository()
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
        let context = if _session_guard.is_some() {
            self.repository().load_context(session_id).await?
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
        let mut lifecycle = crate::inference::AttemptGuard::new(
            self.inference_runtimes().into_iter().cloned().collect(),
            attempt_id.clone(),
        );
        // Keep world snapshots out of every caller's future.
        let result = Box::pin(self.run_attempt(&context, &input, &request_id, &attempt_id)).await;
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
                self.notify_inference_attempt(&attempt_id, None).await;
                if let Err(record_error) = self
                    .storage
                    .fail_attempt(&attempt_id, &error.to_string())
                    .await
                {
                    tracing::error!(%attempt_id, error = %record_error, "failed to persist generation failure");
                }
            }
        }
        lifecycle.disarm();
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
        let mut trace = AttemptTrace::new(&self.storage, attempt_id, request_id);
        let planning = PlanningPipeline {
            storage: &self.storage,
            prompts: PlanningPrompts {
                planner: self.prompts.planner.as_ref(),
                drama_designer: self.drama.as_ref(),
            },
            planner: self.planner.as_deref(),
            background_planner: self.background_planner.as_deref(),
            drama_assessment: self.drama_assessment.as_deref(),
            persona: self.persona.as_deref(),
            event_designer: self.event_designer.as_deref(),
        };
        let plan = Box::pin(planning.plan_world(context, input, &mut trace)).await?;
        let review = ReviewPipeline {
            storage: &self.storage,
            writer: &self.writer,
            corrector: &self.corrector,
            prompts: &self.prompts,
        };
        let review::Reviewed {
            draft: final_result,
            response: final_writer_response,
            balance_labels,
            proposal_rejections,
        } = review
            .generate_reviewed(context, input, request_id, &plan, &mut trace)
            .await?;
        let mut world_snapshot = plan.snapshot;
        if let Some(state) = world_snapshot.as_mut().and_then(|s| s.drama.as_mut()) {
            crate::domain::proposal_feedback::apply(state, &proposal_rejections);
        }
        if !proposal_rejections.is_empty() {
            trace
                .record_stage(
                    "proposal_rejections",
                    "local",
                    "proposal_feedback",
                    &serde_json::to_string(&proposal_rejections)?,
                    crate::inference::types::ModelMetrics::default(),
                )
                .await?;
        }
        let pending_turn_id = Uuid::now_v7().to_string();
        let parent_turn_id = context.session.last_turn_id.clone();
        let turn_sequence = context
            .transcript
            .last()
            .map_or(1, |entry| entry.turn.turn_sequence + 1);
        let narrative_start = world_snapshot
            .as_ref()
            .and_then(|s| s.through_time.as_deref())
            .unwrap_or(&context.current_time);
        if crate::domain::world::timestamp(narrative_start)?
            < crate::domain::world::timestamp(&context.current_time)?
        {
            return Err(Error::InvalidModelOutput(
                "narrative start precedes committed time; nothing committed".into(),
            ));
        }
        let end_time = advance_time(narrative_start, final_result.elapsed_minutes)?;
        if let Some(at) = world_snapshot
            .as_ref()
            .and_then(|s| s.through_time.as_ref())
            && crate::domain::world::timestamp(at)? > crate::domain::world::timestamp(&end_time)?
        {
            return Err(Error::InvalidModelOutput(
                "audited turn time precedes world timeline; nothing committed".into(),
            ));
        }
        let completed = self
            .repository()
            .commit_turn(PendingTurn {
                world_snapshot,
                turn_id: pending_turn_id.clone(),
                request_id: request_id.to_owned(),
                session_id: context.session.id.clone(),
                parent_turn_id,
                turn_sequence,
                user_input: input.to_owned(),
                end_time,
                result: final_result,
                usage: trace.into_usage(),
                attempt_id: attempt_id.to_owned(),
                writer_model: self.writer.model_name().to_owned(),
                // Persist visible model history, but not opaque reasoning state. Subsequent turns
                // already receive the committed narrative and should reason afresh from it.
                writer_response: final_writer_response.without_thought_signatures(),
                context_revision: context.session.context_revision,
            })
            .await?;
        if let (Some(config), Some(labels)) = (&self.prompts.corrector.balance, balance_labels)
            && completed.turn_id == pending_turn_id
            && let Err(error) = self
                .repository()
                .save_balance_labels(
                    &config.version,
                    &[(completed.turn_id.clone(), labels)].into_iter().collect(),
                )
                .await
        {
            // Only a cache: the next turn recognizes this turn again.
            tracing::warn!(%error, turn_id = %completed.turn_id, "balance labels not cached");
        }
        self.notify_inference_attempt(
            attempt_id,
            (completed.turn_id == pending_turn_id).then_some(completed.turn_id.as_str()),
        )
        .await;
        Ok(completed)
    }

    fn inference_runtimes(&self) -> Vec<&crate::inference::Runtime> {
        let mut runtimes = vec![];
        if let Some(r) = self.writer.runtime() {
            runtimes.push(r)
        }
        if let Some(r) = self.corrector.runtime() {
            runtimes.push(r)
        }
        for c in [
            &self.planner,
            &self.background_planner,
            &self.drama_assessment,
            &self.persona,
            &self.event_designer,
        ]
        .into_iter()
        .flatten()
        {
            if let Some(r) = c.runtime() {
                runtimes.push(r)
            }
        }
        runtimes
    }
    async fn notify_inference_attempt(&self, attempt: &str, committed: Option<&str>) {
        for r in self.inference_runtimes() {
            if let Err(e) = r.finish_attempt(attempt, committed).await {
                tracing::warn!(%e,attempt,"backend lifecycle notification failed; next call rebuilds pending context")
            }
        }
    }

    async fn resolve_option(&self, session_id: &str, input: &str) -> Result<String> {
        let trimmed = input.trim();
        let Ok(number) = trimmed.parse::<usize>() else {
            return Ok(input.to_owned());
        };
        if number == 0 {
            return Ok(input.to_owned());
        }
        let options = self.repository().last_options(session_id).await?;
        Ok(options
            .get(number - 1)
            .map_or_else(|| input.to_owned(), |option| option.input.clone()))
    }

    pub fn repository(&self) -> Repository<'_> {
        Repository::new(&self.storage)
    }

    pub fn storage(&self) -> &Storage {
        &self.storage
    }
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
    use super::advance_time;

    #[test]
    fn elapsed_minutes_advance_mechanically() {
        assert_eq!(
            advance_time("2026-09-03T12:59:00+09:00", 2).unwrap(),
            "2026-09-03T13:01:00+09:00"
        );
    }
}
