use super::*;
use serde_json::json;

async fn write_raw_cache(storage: &Storage, namespace: &str, turn: &str, payload: serde_json::Value) {
    storage
        .cache_documents(
            namespace,
            &[(
                turn.into(),
                Document::encode("nekos.expression-tasks", 1, &payload).unwrap(),
            )]
            .into_iter()
            .collect(),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn cache_readback_roundtrips_valid_entries_and_rejects_corrupted_rows() {
    let storage = Storage::open_in_memory().await.unwrap();
    let ns = "nekos.expression-tasks/v1/test";

    let valid = CacheEntry::new(
        "source-fp".into(),
        vec![
            Label::checked("rule-1".into(), "红豆".into(), true, "台词".into()).unwrap(),
            Label::checked("rule-1".into(), "香草".into(), false, String::new()).unwrap(),
        ],
    )
    .check()
    .unwrap();
    save(&storage, ns, "turn-ok", &valid).await.unwrap();
    let loaded = read(&storage, ns, "turn-ok").await.unwrap().unwrap();
    assert_eq!(loaded, valid);

    let corrupted_cases = [
        (
            "unknown-entry-field",
            json!({"source": "s", "labels": [], "extra": true}),
        ),
        (
            "unknown-label-field",
            json!({"source": "s", "labels": [{"rule_id": "r", "actor": "红豆", "present": false, "evidence": "", "extra": 1}]}),
        ),
        ("empty-source", json!({"source": "   ", "labels": []})),
        (
            "empty-rule-id",
            json!({"source": "s", "labels": [{"rule_id": " ", "actor": "红豆", "present": false, "evidence": ""}]}),
        ),
        (
            "empty-actor",
            json!({"source": "s", "labels": [{"rule_id": "r", "actor": "", "present": false, "evidence": ""}]}),
        ),
        (
            "present-without-evidence",
            json!({"source": "s", "labels": [{"rule_id": "r", "actor": "红豆", "present": true, "evidence": "  "}]}),
        ),
        (
            "absent-with-evidence",
            json!({"source": "s", "labels": [{"rule_id": "r", "actor": "红豆", "present": false, "evidence": "台词"}]}),
        ),
        (
            "duplicate-rule-actor",
            json!({"source": "s", "labels": [
                {"rule_id": "r", "actor": "红豆", "present": true, "evidence": "台词"},
                {"rule_id": "r", "actor": "红豆", "present": false, "evidence": ""}
            ]}),
        ),
    ];

    for (name, payload) in corrupted_cases {
        write_raw_cache(&storage, ns, name, payload).await;
        assert!(
            read(&storage, ns, name).await.is_err(),
            "corrupted cache case `{name}` must be rejected"
        );
    }

    let valid_2 = CacheEntry::new(
        "source-fp-2".into(),
        vec![Label::checked("rule-1".into(), "香草".into(), false, String::new()).unwrap()],
    )
    .check()
    .unwrap();
    save(&storage, ns, "turn-ok-2", &valid_2).await.unwrap();
    let batch = read_many(
        &storage,
        ns,
        &[
            "turn-ok".into(),
            "turn-missing".into(),
            "turn-ok-2".into(),
        ],
    )
    .await
    .unwrap();
    assert_eq!(batch.len(), 2);
    assert_eq!(batch["turn-ok"], valid);
    assert_eq!(batch["turn-ok-2"], valid_2);
    assert!(
        read_many(&storage, ns, &["turn-ok".into(), "empty-source".into()])
            .await
            .is_err()
    );
}
