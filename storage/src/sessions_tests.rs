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
async fn fork_owned_uses_pinned_head_instead_of_latest_session_head() {
    let storage = Storage::open_in_memory().await.unwrap();
    let session = storage
        .create_session_with_documents("2026-09-03T12:00:00+09:00", "嘉祥", vec![])
        .await
        .unwrap();
    commit_turn(&storage, &session.id, "turn-1", 1, "2026-09-03T12:10:00+09:00").await;

    let pinned_source = storage.get_session(&session.id).await.unwrap();
    let pinned_boundary = pinned_source.boundary();

    // Advance the session head after capturing the source boundary.
    commit_turn(&storage, &session.id, "turn-2", 2, "2026-09-03T12:20:00+09:00").await;

    // Forking from the captured source must NOT re-fetch the newer latest head `turn-2`.
    assert!(matches!(
        storage
            .fork_owned_from_source(pinned_source.clone(), Some("turn-2"), |_, _| Ok::<(), Error>(()))
            .await,
        Err(Error::TurnNotFound(id)) if id == "turn-2"
    ));
    assert!(matches!(
        storage
            .fork_owned_at_boundary(&pinned_boundary, Some("turn-2"), |_, _| Ok::<(), Error>(()))
            .await,
        Err(Error::TurnNotFound(id)) if id == "turn-2"
    ));

    // Forking at `turn-1` within the pinned head succeeds and preserves `turn-1`'s end_time.
    let (forked_from_source, _) = storage
        .fork_owned_from_source(pinned_source, Some("turn-1"), |_, _| Ok::<(), Error>(()))
        .await
        .unwrap();
    assert_eq!(forked_from_source.last_turn_id.as_deref(), Some("turn-1"));
    assert_eq!(
        storage
            .session_initial_time(&forked_from_source.id)
            .await
            .unwrap(),
        "2026-09-03T12:10:00+09:00"
    );

    let (forked_from_boundary, _) = storage
        .fork_owned_at_boundary(&pinned_boundary, Some("turn-1"), |_, _| Ok::<(), Error>(()))
        .await
        .unwrap();
    assert_eq!(forked_from_boundary.last_turn_id.as_deref(), Some("turn-1"));

    // Sibling branch turns are never visible to `fork_owned_at` on the parent session.
    commit_turn(
        &storage,
        &forked_from_source.id,
        "turn-sibling",
        2,
        "2026-09-03T12:25:00+09:00",
    )
    .await;
    assert!(matches!(
        storage
            .fork_owned_at(&session.id, Some("turn-sibling"), |_, _| Ok::<(), Error>(()))
            .await,
        Err(Error::TurnNotFound(id)) if id == "turn-sibling"
    ));

    // Changing player_character invalidates the stale captured boundary revision.
    storage.set_player_character(&session.id, "时雨").await.unwrap();
    assert!(matches!(
        storage
            .fork_owned_at_boundary(&pinned_boundary, Some("turn-1"), |_, _| Ok::<(), Error>(()))
            .await,
        Err(Error::ConcurrentTurnConflict)
    ));
}
