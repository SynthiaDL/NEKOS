//! Writing owns committed narratives and model-specific native response receipts.
use crate::components::persistence::{Error, Result};
use crate::components::writing::CheckedTurnDraft;
use nekos_contracts::{persistence::Document, state::Unchecked};
use nekos_inference::types::ModelContent;
use nekos_storage::Storage;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const NARRATIVE: &str = "nekos.narrative";
pub const NARRATIVE_VERSION: u32 = 2;
pub const WRITER_RESPONSE: &str = "nekos.response.writer";

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct RawStoredNarrative {
    elapsed_minutes: u32,
    narrative: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NarrativeChecked {
    _private: (),
}

/// Stored committed narrative with typestate tracking DB readback validation.
///
/// ```compile_fail
/// use nekos::components::writing::persistence::CheckedStoredNarrative;
/// fn mutate_checked(stored: &mut CheckedStoredNarrative) {
///     stored.narrative.clear();
/// }
/// ```
///
/// ```compile_fail
/// use nekos::components::writing::persistence::CheckedStoredNarrative;
/// fn deserialize_checked(raw: &str) -> serde_json::Result<CheckedStoredNarrative> {
///     serde_json::from_str(raw)
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredNarrative<State = Unchecked> {
    elapsed_minutes: u32,
    narrative: String,
    _state: State,
}

pub type CheckedStoredNarrative = StoredNarrative<NarrativeChecked>;

impl<'de> Deserialize<'de> for StoredNarrative<Unchecked> {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = RawStoredNarrative::deserialize(deserializer)?;
        Ok(Self::new(raw.elapsed_minutes, raw.narrative))
    }
}

impl StoredNarrative {
    pub fn new(elapsed_minutes: u32, narrative: String) -> Self {
        Self {
            elapsed_minutes,
            narrative,
            _state: Unchecked,
        }
    }

    pub fn check(self) -> Result<CheckedStoredNarrative> {
        if self.narrative.trim().is_empty() {
            return Err(Error::InvalidStoredDocument(format!(
                "{NARRATIVE}：committed narrative must not be empty"
            )));
        }
        Ok(StoredNarrative {
            elapsed_minutes: self.elapsed_minutes,
            narrative: self.narrative,
            _state: NarrativeChecked { _private: () },
        })
    }
}

impl StoredNarrative<NarrativeChecked> {
    pub fn elapsed_minutes(&self) -> u32 {
        self.elapsed_minutes
    }

    pub fn narrative(&self) -> &str {
        &self.narrative
    }

    pub fn into_narrative(self) -> String {
        self.narrative
    }

    pub fn into_unchecked(self) -> StoredNarrative {
        StoredNarrative {
            elapsed_minutes: self.elapsed_minutes,
            narrative: self.narrative,
            _state: Unchecked,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct NativeReceipt {
    model: String,
    message: ModelContent,
}

fn decode_narrative_document(doc: &Document) -> Result<CheckedStoredNarrative> {
    if doc.kind() != NARRATIVE {
        return Err(Error::InvalidStoredDocument(format!(
            "unexpected narrative document kind {:?}",
            doc.kind()
        )));
    }
    if *doc.version() != NARRATIVE_VERSION {
        return Err(Error::InvalidStoredDocument(format!(
            "{NARRATIVE}：不支持版本 {}；请先运行 nekos-storage-migrate check/apply",
            doc.version()
        )));
    }
    let stored: StoredNarrative = doc.decode(NARRATIVE_VERSION).map_err(|error| {
        Error::InvalidStoredDocument(format!(
            "{NARRATIVE}：{error}；请先运行 nekos-storage-migrate check/apply"
        ))
    })?;
    stored.check()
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
) -> Result<BTreeMap<String, CheckedStoredNarrative>> {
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
        let decoded = decode_narrative_document(&doc).unwrap();
        assert_eq!(decoded.elapsed_minutes(), draft.elapsed_minutes);
        assert_eq!(decoded.narrative(), draft.narrative);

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
        let decoded = decode_narrative_document(&doc).unwrap();
        assert_eq!(decoded.elapsed_minutes(), draft.elapsed_minutes);
        assert_eq!(decoded.narrative(), draft.narrative);
    }

    #[test]
    fn narrative_readback_rejects_empty_whitespace_and_wrong_kind_but_allows_historical_speakers() {
        for empty in ["", "   ", "\n\t  "] {
            let doc = Document::<Unchecked>::new(
                NARRATIVE.into(),
                NARRATIVE_VERSION,
                Some(json!({"elapsed_minutes": 1, "narrative": empty})),
            )
            .check()
            .unwrap();
            assert!(
                decode_narrative_document(&doc).is_err(),
                "empty narrative {empty:?} must be rejected"
            );
        }

        let wrong_kind = Document::<Unchecked>::new(
            "nekos.other".into(),
            NARRATIVE_VERSION,
            Some(json!({"elapsed_minutes": 1, "narrative": "香草：你好。"})),
        )
        .check()
        .unwrap();
        assert!(decode_narrative_document(&wrong_kind).is_err());

        // Historical turns can predate a player_character switch, so DB readback checks
        // non-empty narrative without rejecting dialogue prefixed by any speaker name.
        let historical = Document::<Unchecked>::new(
            NARRATIVE.into(),
            NARRATIVE_VERSION,
            Some(json!({"elapsed_minutes": 2, "narrative": "嘉祥：旧存档里的发言。"})),
        )
        .check()
        .unwrap();
        let decoded = decode_narrative_document(&historical).unwrap();
        assert_eq!(decoded.elapsed_minutes(), 2);
        assert_eq!(decoded.narrative(), "嘉祥：旧存档里的发言。");
        assert_eq!(decoded.into_narrative(), "嘉祥：旧存档里的发言。");
    }

    #[test]
    fn writer_response_receipt_rejects_unknown_fields() {
        let valid = Document::<Unchecked>::new(
            WRITER_RESPONSE.into(),
            1,
            Some(json!({
                "model": "gpt-test",
                "message": { "role": "model", "parts": [{ "text": "ok" }] }
            })),
        )
        .check()
        .unwrap();
        let decoded: NativeReceipt = valid.decode(1).unwrap();
        assert_eq!(decoded.model, "gpt-test");

        let with_unknown = Document::<Unchecked>::new(
            WRITER_RESPONSE.into(),
            1,
            Some(json!({
                "model": "gpt-test",
                "message": { "role": "model", "parts": [{ "text": "ok" }] },
                "unexpected_extra": true
            })),
        )
        .check()
        .unwrap();
        assert!(with_unknown.decode::<NativeReceipt>(1).is_err());
    }
}
