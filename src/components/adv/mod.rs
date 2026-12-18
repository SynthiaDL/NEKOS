//! Presentation-only background selection. No world state or writer history.
mod boundary;
use crate::components::{
    context::{LogicalContext, TurnContext, authority_for_turn_ids},
    writing::CheckedTurnDraft,
};
pub(crate) use boundary::ImageLease;
pub use boundary::{
    Binding, Cache, Checked, CheckedTrack, Failure, Job, Painting, Policy, Settings, Timeline,
    opening_background,
};
use nekos_inference::types::{CallInput, CallOptions, StructuredRequest};
use serde::Serialize;

#[derive(Serialize)]
struct Image {
    id: &'static str,
    title: &'static str,
    space: &'static str,
    condition: &'static str,
    #[serde(skip)]
    url: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/adv_catalog.rs"));

fn image(id: &str) -> Option<&'static Image> {
    CATALOG.iter().find(|item| item.id == id)
}

// Mirrors the Web reader's paragraphs, including JS whitespace, CRLF and
// unfinished bracketed narration. The speaker markup stays in the model input.
fn paragraphs(text: &str) -> Vec<String> {
    let space = |c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}';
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
        let mut pages = paragraphs(turn.input);
        let input_pages = pages.len();
        pages.extend(paragraphs(&draft.narrative));
        let mut payload = serde_json::json!({
            "catalog": CATALOG, "start": start, "viewpoint": turn.context.session.player_character,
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
