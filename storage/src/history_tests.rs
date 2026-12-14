use super::*;
use nekos_contracts::persistence::{AttemptKind, CheckedGenerationAttempt, CommitBatch};

async fn commit_turn(
    storage: &Storage,
    session_id: &str,
    turn_id: &str,
    turn_sequence: u64,
    end_time: &str,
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
            user_input: format!("input-{turn_id}"),
            end_time: end_time.to_owned(),
            usage: vec![],
            attempt_id,
            documents: vec![],
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn history_at_pins_to_captured_boundary_and_enforces_branch_isolation() {
    let storage = Storage::open_in_memory().await.unwrap();
    let session = storage
        .create_session_with_documents("2026-09-03T12:00:00+09:00", "嘉祥", vec![])
        .await
        .unwrap();
    let empty_boundary = session.boundary();

    commit_turn(&storage, &session.id, "turn-1", 1, "2026-09-03T12:10:00+09:00").await;
    let turn1_boundary = storage.boundary(&session.id).await.unwrap();

    commit_turn(&storage, &session.id, "turn-2", 2, "2026-09-03T12:20:00+09:00").await;
    let turn2_boundary = storage.boundary(&session.id).await.unwrap();

    assert!(storage.history_at(&empty_boundary).await.unwrap().is_empty());
    let at_turn1 = storage.history_at(&turn1_boundary).await.unwrap();
    assert_eq!(at_turn1.len(), 1);
    assert_eq!(at_turn1[0].id, "turn-1");
    let at_turn2 = storage.history_at(&turn2_boundary).await.unwrap();
    assert_eq!(at_turn2.len(), 2);
    assert_eq!(at_turn2[1].id, "turn-2");

    let sibling = storage
        .fork_at(&session.id, Some("turn-1"))
        .await
        .unwrap();
    commit_turn(&storage, &sibling.id, "turn-sibling", 2, "2026-09-03T12:25:00+09:00").await;
    let sibling_on_parent = Boundary {
        session_id: session.id.clone(),
        head: Some("turn-sibling".into()),
        context_revision: turn2_boundary.context_revision,
    };
    assert!(matches!(
        storage.history_at(&sibling_on_parent).await,
        Err(Error::TurnNotFound(id)) if id == "turn-sibling"
    ));

    let missing_session = Boundary {
        session_id: "missing-session".into(),
        head: None,
        context_revision: 0,
    };
    assert!(matches!(
        storage.history_at(&missing_session).await,
        Err(Error::SessionNotFound(id)) if id == "missing-session"
    ));
}
