use uuid::Uuid;

use crate::{
    Error, Result,
    model_client::ModelClient,
    model_input::{renderer_input, simulator_input},
    runtime_types::{CompletedTurn, PendingTurn, RenderedOption, RendererResult, SimulatorResult},
    storage::Storage,
};

pub struct Orchestrator<M> {
    storage: Storage,
    model: M,
    renderer_style: String,
    renderer_enabled: bool,
}

impl<M: ModelClient> Orchestrator<M> {
    pub fn new(storage: Storage, model: M, renderer_style: String) -> Self {
        Self {
            storage,
            model,
            renderer_style,
            renderer_enabled: true,
        }
    }

    #[must_use]
    pub const fn with_renderer_enabled(mut self, enabled: bool) -> Self {
        self.renderer_enabled = enabled;
        self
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
        let end_time = advance_time(&context.current_time, simulated.value.elapsed_minutes)?;
        let (rendered, usage) = if self.renderer_enabled {
            let output = self
                .model
                .render(
                    &renderer_input(
                        &simulated.value,
                        &self.renderer_style,
                        &context.character_canon,
                        &context.session.player_character,
                    ),
                    &format!("{session_id}:renderer"),
                )
                .await?;
            (output.value, vec![simulated.usage.clone(), output.usage])
        } else {
            (
                render_directly(&simulated.value),
                vec![simulated.usage.clone()],
            )
        };
        rendered.validate_against(&simulated.value)?;

        self.storage
            .commit_turn(PendingTurn {
                turn_id,
                request_id,
                session_id: session_id.to_owned(),
                parent_turn_id,
                turn_sequence,
                user_input: input,
                end_time,
                rendered,
                usage,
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

fn render_directly(simulated: &SimulatorResult) -> RendererResult {
    RendererResult {
        narrative: simulated.narrative.clone(),
        options: simulated
            .options
            .iter()
            .map(|option| RenderedOption {
                label: option.input.clone(),
                input: option.input.clone(),
            })
            .collect(),
    }
}

fn advance_time(current: &str, elapsed_minutes: u32) -> Result<String> {
    use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};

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
    use super::{advance_time, render_directly};
    use crate::runtime_types::{SimulatorResult, UserOption};

    #[test]
    fn invariant_direct_render_preserves_narrative_and_option_input() {
        let simulated = SimulatorResult {
            elapsed_minutes: 1,
            narrative: "[门被推开。]\n巧克力：*竖起耳朵*主人，欢迎回来！".into(),
            options: vec![UserOption {
                input: "嘉祥：*摸摸巧克力的头*我回来了。".into(),
            }],
        };

        let rendered = render_directly(&simulated);
        assert_eq!(
            rendered.narrative,
            "[门被推开。]\n巧克力：*竖起耳朵*主人，欢迎回来！"
        );
        assert_eq!(rendered.options[0].label, simulated.options[0].input);
        assert_eq!(rendered.options[0].input, simulated.options[0].input);
    }

    #[test]
    fn invariant_elapsed_minutes_mechanically_advances_turn_time() {
        assert_eq!(
            advance_time("2026-09-03T12:59:00+09:00", 2).unwrap(),
            "2026-09-03T13:01:00+09:00"
        );
    }
}
