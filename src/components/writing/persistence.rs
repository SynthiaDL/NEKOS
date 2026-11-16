//! Writing owns committed narratives and model-specific native response receipts.
use crate::components::persistence::{Error, Result};
use crate::components::writing::TurnDraft;
use crate::contracts::persistence::Document;
use crate::inference::types::ModelContent;
use crate::storage::Storage;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const NARRATIVE: &str = "nekos.narrative";
pub const NARRATIVE_VERSION: u32 = 2;
pub const WRITER_RESPONSE: &str = "nekos.response.writer";

#[derive(Serialize, Deserialize)]
struct NativeReceipt {
    model: String,
    message: ModelContent,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NarrativeV1Wire {
    #[serde(default)]
    elapsed_minutes: u32,
    narrative: String,
    #[serde(default)]
    options: Vec<serde_json::Value>,
}

fn migrate_v1_to_v2(wire: NarrativeV1Wire) -> TurnDraft {
    let _ = wire.options;
    TurnDraft {
        elapsed_minutes: wire.elapsed_minutes,
        narrative: wire.narrative,
    }
}

fn decode_narrative_document(doc: &Document) -> Result<TurnDraft> {
    match *doc.version() {
        NARRATIVE_VERSION => Ok(doc.decode(NARRATIVE_VERSION)?),
        1 => Ok(migrate_v1_to_v2(doc.decode(1)?)),
        other => Err(Error::InvalidStoredDocument(format!(
            "{NARRATIVE}: unsupported version {other}"
        ))),
    }
}

pub(crate) fn narrative_document(draft: &TurnDraft) -> Result<Document> {
    Ok(Document::encode(NARRATIVE, NARRATIVE_VERSION, draft)?)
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
        .map(|(id, doc)| Ok((id, decode_narrative_document(&doc)?)))
        .collect()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::state::Unchecked;
    use serde_json::json;

    #[test]
    fn narrative_document_writes_v2_without_options_and_v2_rejects_unknown_fields() {
        let draft = TurnDraft {
            elapsed_minutes: 3,
            narrative: "巧克力：欢迎回来！".into(),
        };
        let doc = narrative_document(&draft).unwrap();
        assert_eq!(*doc.version(), 2);
        let payload = doc.payload().as_ref().unwrap();
        assert!(payload.get("options").is_none());
        assert_eq!(payload["elapsed_minutes"], 3);
        assert_eq!(payload["narrative"], "巧克力：欢迎回来！");
        assert_eq!(decode_narrative_document(&doc).unwrap(), draft);

        let v2_with_options = Document::<Unchecked>::new(
            NARRATIVE.into(),
            2,
            Some(json!({"elapsed_minutes": 1, "narrative": "香草：你好。", "options": []})),
        )
        .check()
        .unwrap();
        assert!(decode_narrative_document(&v2_with_options).is_err());

        let v2_unknown = Document::<Unchecked>::new(
            NARRATIVE.into(),
            2,
            Some(json!({"narrative": "香草：你好。", "extra": 1})),
        )
        .check()
        .unwrap();
        assert!(decode_narrative_document(&v2_unknown).is_err());

        let v3 = Document::<Unchecked>::new(
            NARRATIVE.into(),
            3,
            Some(json!({"narrative": "香草：你好。"})),
        )
        .check()
        .unwrap();
        assert!(decode_narrative_document(&v3).is_err());
    }

    #[test]
    fn narrative_v1_with_options_migrates_cleanly_and_rejects_unknown_fields() {
        let v1_with_options = Document::<Unchecked>::new(
            NARRATIVE.into(),
            1,
            Some(json!({
                "elapsed_minutes": 2,
                "narrative": "香草：早安。",
                "options": [{"label": "回应", "input": "嘉祥：早安。"}]
            })),
        )
        .check()
        .unwrap();
        assert_eq!(
            decode_narrative_document(&v1_with_options).unwrap(),
            TurnDraft {
                elapsed_minutes: 2,
                narrative: "香草：早安。".into(),
            }
        );

        let v1_minimal = Document::<Unchecked>::new(
            NARRATIVE.into(),
            1,
            Some(json!({"narrative": "巧克力：喵！"})),
        )
        .check()
        .unwrap();
        assert_eq!(
            decode_narrative_document(&v1_minimal).unwrap(),
            TurnDraft {
                elapsed_minutes: 0,
                narrative: "巧克力：喵！".into(),
            }
        );

        let v1_unknown = Document::<Unchecked>::new(
            NARRATIVE.into(),
            1,
            Some(json!({"narrative": "巧克力：喵！", "unexpected": true})),
        )
        .check()
        .unwrap();
        assert!(decode_narrative_document(&v1_unknown).is_err());
    }
}
