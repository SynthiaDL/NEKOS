//! Writing owns committed narratives and model-specific native response receipts.
use crate::components::persistence::{Error, Result};
use crate::components::writing::{CheckedTurnDraft, TurnDraftData};
use nekos_contracts::persistence::Document;
use nekos_inference::types::ModelContent;
use nekos_storage::Storage;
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

fn decode_narrative_document(doc: &Document) -> Result<TurnDraftData> {
    if *doc.version() != NARRATIVE_VERSION {
        return Err(Error::InvalidStoredDocument(format!(
            "{NARRATIVE}：不支持版本 {}；请先运行 nekos-storage-migrate check/apply",
            doc.version()
        )));
    }
    doc.decode(NARRATIVE_VERSION).map_err(|error| {
        Error::InvalidStoredDocument(format!(
            "{NARRATIVE}：{error}；请先运行 nekos-storage-migrate check/apply"
        ))
    })
}

pub(crate) fn narrative_document(draft: &CheckedTurnDraft) -> Result<Document> {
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
) -> Result<BTreeMap<String, TurnDraftData>> {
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
    use nekos_contracts::state::Unchecked;
    use serde_json::json;

    #[test]
    fn narrative_document_writes_v2_without_options_and_v2_rejects_unknown_fields() {
        let draft = crate::components::writing::TurnDraft::new(3, "巧克力：欢迎回来！".into())
            .check("嘉祥")
            .unwrap();
        let doc = narrative_document(&draft).unwrap();
        assert_eq!(*doc.version(), 2);
        let payload = doc.payload().as_ref().unwrap();
        assert!(payload.get("options").is_none());
        assert_eq!(payload["elapsed_minutes"], 3);
        assert_eq!(payload["narrative"], "巧克力：欢迎回来！");
        assert_eq!(decode_narrative_document(&doc).unwrap(), *draft);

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
    fn narrative_rejects_v1_and_requires_explicit_zero_minutes() {
        let old =
            Document::<Unchecked>::new(NARRATIVE.into(), 1, Some(json!({"narrative":"旧正文"})))
                .check()
                .unwrap();
        assert!(
            decode_narrative_document(&old)
                .unwrap_err()
                .to_string()
                .contains("nekos-storage-migrate")
        );
        let missing =
            Document::<Unchecked>::new(NARRATIVE.into(), 2, Some(json!({"narrative":"正文"})))
                .check()
                .unwrap();
        assert!(decode_narrative_document(&missing).is_err());
        let draft = crate::components::writing::TurnDraft::new(0, "正文".into())
            .check("嘉祥")
            .unwrap();
        let doc = narrative_document(&draft).unwrap();
        assert_eq!(doc.payload().as_ref().unwrap()["elapsed_minutes"], 0);
        assert_eq!(decode_narrative_document(&doc).unwrap(), *draft);
    }
}
