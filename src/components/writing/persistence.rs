//! Writing owns committed narratives and model-specific native response receipts.
use crate::components::persistence::Result;
use crate::components::writing::{SuggestedOption, TurnDraft};
use crate::contracts::persistence::Document;
use crate::inference::types::ModelContent;
use crate::storage::Storage;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const NARRATIVE: &str = "nekos.narrative";
pub const WRITER_RESPONSE: &str = "nekos.response.writer";

#[derive(Serialize, Deserialize)]
struct NativeReceipt {
    model: String,
    message: ModelContent,
}

pub(crate) fn narrative_document(draft: &TurnDraft) -> Result<Document> {
    Ok(Document::encode(NARRATIVE, 1, draft)?)
}

pub(crate) fn writer_response_document(model: String, message: ModelContent) -> Result<Document> {
    Ok(Document::encode(
        WRITER_RESPONSE,
        1,
        &NativeReceipt { model, message },
    )?)
}

pub(crate) async fn narratives(
    storage: &Storage,
    ids: &[String],
) -> Result<BTreeMap<String, TurnDraft>> {
    storage
        .documents_at_turns(ids, NARRATIVE)
        .await?
        .into_iter()
        .map(|(id, doc)| Ok((id, doc.decode(1)?)))
        .collect()
}

pub async fn last_options(storage: &Storage, session_id: &str) -> Result<Vec<SuggestedOption>> {
    let session = storage.get_session(session_id).await?;
    let Some(id) = session.last_turn_id else {
        return Ok(vec![]);
    };
    Ok(narratives(storage, std::slice::from_ref(&id))
        .await?
        .remove(&id)
        .map_or_else(Vec::new, |d| d.options))
}

pub async fn writer_response(
    storage: &Storage,
    turn_id: &str,
    model: &str,
) -> Result<Option<ModelContent>> {
    Ok(writer_responses(storage, vec![turn_id.into()], model)
        .await?
        .remove(turn_id))
}

pub(crate) async fn writer_responses(
    storage: &Storage,
    turn_ids: Vec<String>,
    model: &str,
) -> Result<BTreeMap<String, ModelContent>> {
    let mut responses = BTreeMap::new();
    for (id, doc) in storage
        .documents_at_turns(&turn_ids, WRITER_RESPONSE)
        .await?
    {
        let receipt: NativeReceipt = doc.decode(1)?;
        if receipt.model == model {
            responses.insert(id, receipt.message);
        }
    }
    Ok(responses)
}
