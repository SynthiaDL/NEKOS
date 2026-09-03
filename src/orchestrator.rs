use uuid::Uuid;

use crate::{
    Error, Result,
    model_client::ModelClient,
    model_input::{compaction_input, renderer_input, simulator_input},
    runtime_types::{CompletedTurn, PendingTurn, TimelineEntry},
    storage::Storage,
};

pub struct Orchestrator<M> {
    storage: Storage,
    model: M,
    compaction_threshold: usize,
    renderer_style: String,
}

impl<M: ModelClient> Orchestrator<M> {
    pub fn new(
        storage: Storage,
        model: M,
        compaction_threshold: usize,
        renderer_style: String,
    ) -> Self {
        Self {
            storage,
            model,
            compaction_threshold,
            renderer_style,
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

        let mut context = self.storage.load_context(session_id).await?;
        if context.estimated_tokens() >= self.compaction_threshold
            && let Some(last_turn) = context.session.last_turn_id.clone()
        {
            let history = self.storage.history(session_id).await?;
            let sequence = history.last().map_or(0, |turn| turn.turn_sequence);
            match self
                .model
                .compact(
                    &compaction_input(&context),
                    &format!("{session_id}:simulator"),
                )
                .await
            {
                Ok(output) if !output.value.state.trim().is_empty() => {
                    self.storage
                        .save_compacted_state(
                            session_id,
                            &last_turn,
                            sequence,
                            &context.current_time,
                            &output.value.state,
                        )
                        .await?;
                    context = self.storage.load_context(session_id).await?;
                }
                Ok(_) => tracing::warn!("discarding mechanically invalid compaction result"),
                Err(error) => {
                    tracing::warn!(%error, "compaction failed; continuing with previous epoch");
                }
            }
        }

        let parent_turn_id = context.session.last_turn_id.clone();
        let turn_sequence = self
            .storage
            .history(session_id)
            .await?
            .last()
            .map_or(1, |turn| turn.turn_sequence + 1);
        let turn_id = Uuid::now_v7().to_string();
        let simulated = self
            .model
            .simulate(
                &simulator_input(&context, &input),
                &format!("{session_id}:simulator"),
            )
            .await?;
        simulated.value.validate()?;
        let end_time = timeline_end_time(&context.current_time, &simulated.value.timeline)?;
        let rendered = self
            .model
            .render(
                &renderer_input(&simulated.value.resolved_turn, &self.renderer_style),
                &format!("{session_id}:renderer"),
            )
            .await?;
        rendered
            .value
            .validate_against(&simulated.value.resolved_turn)?;

        self.storage
            .commit_turn(PendingTurn {
                turn_id,
                request_id,
                session_id: session_id.to_owned(),
                parent_turn_id,
                turn_sequence,
                user_input: input,
                end_time,
                simulator: simulated.value,
                rendered: rendered.value,
                usage: vec![simulated.usage, rendered.usage],
            })
            .await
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

fn timeline_end_time(current: &str, timeline: &[TimelineEntry]) -> Result<String> {
    use time::{OffsetDateTime, format_description::well_known::Rfc3339};

    let mut effective = OffsetDateTime::parse(current, &Rfc3339)
        .map_err(|error| Error::InvalidWorldTime(error.to_string()))?;
    let mut end_time = current.to_owned();
    for entry in timeline {
        if let TimelineEntry::Time { value } = entry {
            let next = OffsetDateTime::parse(value, &Rfc3339)
                .map_err(|error| Error::InvalidWorldTime(error.to_string()))?;
            if next < effective {
                return Err(Error::InvalidWorldTime(format!(
                    "timeline moves backward from {end_time} to {value}"
                )));
            }
            effective = next;
            end_time.clone_from(value);
        }
    }
    Ok(end_time)
}
