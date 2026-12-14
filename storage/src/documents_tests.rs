use super::*;
use nekos_contracts::persistence::{AttemptKind, CheckedGenerationAttempt, CommitBatch};
use serde_json::json;

const TEST_KIND: &str = "test.inherited";

async fn commit_turn(
    storage: &Storage,
    session_id: &str,
    turn_id: &str,
    turn_sequence: u64,
    documents: Vec<Document>,
) {
    let expected = storage.boundary(session_id).await.unwrap();
    let attempt_id = format!("attempt-{turn_id}");
    let request_id = format!("req-{turn_id}");
    storage
        .start_attempt(CheckedGenerationAttempt::running(
            attempt_id.clone(),
            session_id.to_owned(),
            request_id.clone(),
            expected.head.clone(),
            AttemptKind::Turn,
        ))
        .await
        .unwrap();
    storage
        .commit_batch(CommitBatch {
            expected,
            turn_id: turn_id.to_owned(),
            request_id,
            turn_sequence,
            user_input: format!("input-{turn_sequence}"),
            end_time: format!("2026-09-03T12:{turn_sequence:02}:00+09:00"),
            usage: vec![],
            attempt_id,
            documents,
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn inherited_documents_at_turns_matches_document_at_across_writes_tombstones_and_forks() {
    let storage = Storage::open_in_memory().await.unwrap();
    let init_doc = Document::encode(TEST_KIND, 1, &json!({ "v": "init" })).unwrap();
    let session = storage
        .create_session_with_documents("2026-09-03T12:00:00+09:00", "嘉祥", vec![init_doc])
        .await
        .unwrap();

    // t1: inherits initial
    commit_turn(&storage, &session.id, "t1", 1, vec![]).await;
    // t2: writes v2
    commit_turn(
        &storage,
        &session.id,
        "t2",
        2,
        vec![Document::encode(TEST_KIND, 1, &json!({ "v": "t2" })).unwrap()],
    )
    .await;
    // t3: inherits v2
    commit_turn(&storage, &session.id, "t3", 3, vec![]).await;
    // t4: tombstone terminates inheritance
    commit_turn(
        &storage,
        &session.id,
        "t4",
        4,
        vec![Document::deleted(TEST_KIND).unwrap()],
    )
    .await;
    // t5: still terminated by tombstone (must NOT fall back to t2 or init)
    commit_turn(&storage, &session.id, "t5", 5, vec![]).await;
    // t6: writes v6
    commit_turn(
        &storage,
        &session.id,
        "t6",
        6,
        vec![Document::encode(TEST_KIND, 1, &json!({ "v": "t6" })).unwrap()],
    )
    .await;
    // t7: inherits v6
    commit_turn(&storage, &session.id, "t7", 7, vec![]).await;

    let boundary = storage.boundary(&session.id).await.unwrap();
    let chain: Vec<String> = (1..=7).map(|n| format!("t{n}")).collect();
    let targets: Vec<usize> = (0..7).collect();
    let batched = storage
        .inherited_documents_at_turns(&boundary, &chain, &targets, TEST_KIND)
        .await
        .unwrap();

    for (idx, turn_id) in chain.iter().enumerate() {
        let mut single_boundary = boundary.clone();
        single_boundary.head = Some(turn_id.clone());
        let expected = storage.document_at(&single_boundary, TEST_KIND).await.unwrap();
        assert_eq!(batched[&idx], expected, "mismatch at {turn_id}");
    }
    assert_eq!(
        batched[&0].as_ref().unwrap().payload(),
        &Some(json!({ "v": "init" }))
    );
    assert_eq!(
        batched[&1].as_ref().unwrap().payload(),
        &Some(json!({ "v": "t2" }))
    );
    assert_eq!(
        batched[&2].as_ref().unwrap().payload(),
        &Some(json!({ "v": "t2" }))
    );
    assert!(batched[&3].is_none());
    assert!(batched[&4].is_none());
    assert_eq!(
        batched[&5].as_ref().unwrap().payload(),
        &Some(json!({ "v": "t6" }))
    );
    assert_eq!(
        batched[&6].as_ref().unwrap().payload(),
        &Some(json!({ "v": "t6" }))
    );

    // Corrupt an overwritten intermediate commit (t2) and query only t6/t7:
    // effective resolution must never read or decode overwritten earlier rows.
    storage
        .connection
        .call(|db| {
            db.execute(
                "UPDATE commit_documents SET payload_json = 'corrupt'
                     WHERE turn_id = 't2' AND kind = ?1",
                [TEST_KIND],
            )?;
            Ok::<(), rusqlite::Error>(())
        })
        .await
        .unwrap();
    let tail_only = storage
        .inherited_documents_at_turns(&boundary, &chain, &[5, 6], TEST_KIND)
        .await
        .unwrap();
    assert_eq!(
        tail_only[&5].as_ref().unwrap().payload(),
        &Some(json!({ "v": "t6" }))
    );
    assert_eq!(
        tail_only[&6].as_ref().unwrap().payload(),
        &Some(json!({ "v": "t6" }))
    );

    // Sibling branch isolation: a turn from a sibling fork must be rejected.
    let fork = storage.fork_at(&session.id, Some("t3")).await.unwrap();
    commit_turn(&storage, &fork.id, "t4-fork", 4, vec![]).await;
    let sibling_chain = vec!["t1".into(), "t2".into(), "t3".into(), "t4-fork".into()];
    assert!(matches!(
        storage
            .inherited_documents_at_turns(&boundary, &sibling_chain, &[3], TEST_KIND)
            .await,
        Err(Error::TurnNotFound(id)) if id == "t4-fork"
    ));
}

#[tokio::test]
async fn inherited_documents_at_turns_crosses_chunk_boundaries() {
    let storage = Storage::open_in_memory().await.unwrap();
    let init_doc = Document::encode(TEST_KIND, 1, &json!({ "v": "init" })).unwrap();
    let session = storage
        .create_session_with_documents("2026-09-03T12:00:00+09:00", "嘉祥", vec![init_doc])
        .await
        .unwrap();
    let session_id = session.id.clone();
    storage
        .connection
        .call(move |db| {
            let tx = db.transaction()?;
            for idx in 0..505usize {
                let id = format!("turn-{idx:04}");
                let parent = idx.checked_sub(1).map(|p| format!("turn-{p:04}"));
                tx.execute(
                    "INSERT INTO turns(id, session_id, parent_turn_id, request_id, turn_sequence, user_input, end_time, usage_json)
                         VALUES(?1, ?2, ?3, ?1, ?4, '', '2026-09-03T12:00:00+09:00', '[]')",
                    rusqlite::params![id, session_id, parent, idx + 1],
                )?;
                if idx == 3 {
                    tx.execute(
                        "INSERT INTO commit_documents(turn_id, kind, version, payload_json)
                             VALUES(?1, ?2, 1, ?3)",
                        rusqlite::params![id, TEST_KIND, r#"{"v":"turn-3"}"#],
                    )?;
                } else if idx == 502 {
                    tx.execute(
                        "INSERT INTO commit_documents(turn_id, kind, version, payload_json)
                             VALUES(?1, ?2, 1, NULL)",
                        rusqlite::params![id, TEST_KIND],
                    )?;
                }
            }
            tx.execute(
                "UPDATE session_last_turns SET last_turn_id = 'turn-0504' WHERE session_id = ?1",
                [&session_id],
            )?;
            tx.commit()?;
            Ok::<(), rusqlite::Error>(())
        })
        .await
        .unwrap();

    let boundary = storage.boundary(&session.id).await.unwrap();
    let chain: Vec<String> = (0..505).map(|i| format!("turn-{i:04}")).collect();
    let loaded = storage
        .inherited_documents_at_turns(&boundary, &chain, &[1, 501, 503, 504], TEST_KIND)
        .await
        .unwrap();
    assert_eq!(
        loaded[&1].as_ref().unwrap().payload(),
        &Some(json!({ "v": "init" }))
    );
    assert_eq!(
        loaded[&501].as_ref().unwrap().payload(),
        &Some(json!({ "v": "turn-3" }))
    );
    assert!(loaded[&503].is_none());
    assert!(loaded[&504].is_none());
}
