use super::*;
use serde_json::json;

#[tokio::test]
async fn cached_documents_batches_across_chunk_boundary_with_missing_and_isolated_namespaces() {
    let storage = Storage::open_in_memory().await.unwrap();
    let ns_a = "ns-a/v1";
    let ns_b = "ns-b/v1";

    let mut entries_a = BTreeMap::new();
    for index in 0..505usize {
        let doc = Document::encode("test.derived", 1, &json!({ "index": index })).unwrap();
        entries_a.insert(format!("k{index:04}"), doc);
    }
    storage.cache_documents(ns_a, &entries_a).await.unwrap();

    let entries_b = BTreeMap::from([(
        "k0001".into(),
        Document::encode("test.derived", 1, &json!({ "index": 9999 })).unwrap(),
    )]);
    storage.cache_documents(ns_b, &entries_b).await.unwrap();

    // Corrupt an unselected row in ns_a to verify batched IN lookup never touches unselected keys.
    storage
        .connection
        .call(move |db| {
            db.execute(
                "UPDATE derived_documents SET payload_json = 'not-json'
                     WHERE namespace = ?1 AND cache_key = ?2",
                [ns_a, "k0504"],
            )?;
            Ok::<(), rusqlite::Error>(())
        })
        .await
        .unwrap();

    assert!(storage.cached_documents(ns_a, &[]).await.unwrap().is_empty());

    let single = storage
        .cached_documents(ns_a, &["k0001".into()])
        .await
        .unwrap();
    assert_eq!(single.len(), 1);
    assert_eq!(
        single["k0001"].payload(),
        &Some(json!({ "index": 1 }))
    );

    let mut query_keys: Vec<String> = (0..503).rev().map(|i| format!("k{i:04}")).collect();
    query_keys.push("missing-1".into());
    query_keys.push("k0001".into()); // duplicate across chunk boundary
    query_keys.push("missing-2".into());

    let loaded = storage.cached_documents(ns_a, &query_keys).await.unwrap();
    assert_eq!(loaded.len(), 503);
    assert!(!loaded.contains_key("missing-1"));
    assert!(!loaded.contains_key("missing-2"));
    assert!(!loaded.contains_key("k0503"));
    assert!(!loaded.contains_key("k0504"));
    assert_eq!(loaded["k0000"].payload(), &Some(json!({ "index": 0 })));
    assert_eq!(loaded["k0502"].payload(), &Some(json!({ "index": 502 })));

    let loaded_b = storage
        .cached_documents(ns_b, &["k0000".into(), "k0001".into()])
        .await
        .unwrap();
    assert_eq!(loaded_b.len(), 1);
    assert_eq!(loaded_b["k0001"].payload(), &Some(json!({ "index": 9999 })));
}
