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
