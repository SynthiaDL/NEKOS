//! Presentation-only background selection and sprite direction.
mod boundary;
use crate::components::{
    context::{LogicalContext, TurnContext, authority_for_turn_ids},
    writing::CheckedTurnDraft,
};
pub use boundary::{
    Action, Binding, Cache, Camera, Catalog, Checked, CheckedTrack, Cue, Decision, Directed,
    Direction, DirectionExpression, DirectionFrame, DirectionSlot, Director, IdleFrame,
    IdlePortrait, IdleTimelines, Installation, Job, Painting, Policy, Portraits, Protocol,
    Rejection, Repair, Scope, Settings, Timeline, Transition, line_dialogue,
};
pub(crate) use boundary::{CacheSnapshot, ImageLease, ImageReference};
use nekos_inference::types::{CallInput, CallOptions, StructuredRequest};

// Mirrors the Web reader's paragraphs, including JS whitespace, CRLF and
// unfinished bracketed narration. The speaker markup stays in the model input.
fn space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

fn paragraphs(text: &str) -> Vec<String> {
    let mut pages = vec![];
    let mut block = vec![];
    for line in text.split("\r\n").flat_map(|part| part.split('\n')) {
        let trimmed = line.trim_matches(space);
        if !block.is_empty() || trimmed.starts_with('[') {
            block.push(line);
            if trimmed.ends_with(']') {
                pages.push(block.join("\n"));
                block.clear();
            }
        } else if !trimmed.is_empty() {
            pages.push(line.to_owned());
        }
    }
    if !block.is_empty() {
        pages.push(block.join("\n"));
    }
    pages
}

pub fn turn_pages(input: &str, narrative: &str) -> (usize, Vec<String>) {
    let mut pages = paragraphs(input);
    let input_pages = pages.len();
    pages.extend(paragraphs(narrative));
    (input_pages, pages)
}

pub struct Selection<'a> {
    timeline: &'a Timeline,
    painting: Option<&'a Painting<Checked>>,
    viewpoint: &'a str,
    start: &'a str,
    input_pages: usize,
    page_count: usize,
}

impl<'a> Selection<'a> {
    pub fn prepare<C>(
        timeline: &'a Timeline,
        turn: &TurnContext<'a>,
        draft: &CheckedTurnDraft,
        binding: &'a Binding<C>,
    ) -> crate::Result<Option<(Self, StructuredRequest)>> {
        let painting = binding.painting().map(AsRef::as_ref);
        let Some(start) = timeline.start(turn.context, painting.is_some()) else {
            return Ok(None);
        };
        let (input_pages, pages) = turn_pages(turn.input, &draft.narrative);
        let mut payload = serde_json::json!({
            "catalog": timeline.assets.selection(painting.is_some()), "start": start, "viewpoint": turn.context.session.player_character,
            "input_pages": input_pages, "pages": pages,
        });
        let schema = if let Some(paint) = painting {
            payload["locations"] = serde_json::to_value(timeline.catalog())?;
            payload["predict"] = paint.policy().predict().into();
            payload["remaining"] = paint
                .policy()
                .max_places()
                .get()
                .saturating_sub(timeline.registry_len())
                .into();
            payload["max_new"] = paint.policy().max_new().get().into();
            boundary::expanded_schema()?
        } else {
            boundary::schema()?
        };
        let input = CallInput::Text(serde_json::to_string(&payload)?);
        let authority = authority_for_turn_ids(
            turn.context,
            turn.attempt_id,
            turn.request_id,
            "adv_selection",
            vec![],
        );
        let request = StructuredRequest {
            name: "adv_selection".into(),
            instructions: binding.instructions().into(),
            logical_context: Some(LogicalContext::snapshot(input.clone(), Some(authority))),
            input,
            schema,
            options: CallOptions::default(),
        };
        Ok(Some((
            Self {
                timeline,
                painting,
                viewpoint: &turn.context.session.player_character,
                start,
                input_pages,
                page_count: pages.len(),
            },
            request,
        )))
    }
}

#[cfg(test)]
mod tests;
