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
async fn player_change_checks_normalized_names_and_rejects_stale_revisions() {
    let storage = Storage::open_in_memory().await.unwrap();
    let session = storage
        .create_session_with_documents("2026-09-03T12:00:00Z", " 嘉祥 ", vec![])
        .await
        .unwrap();
    assert_eq!(session.player_character, "嘉祥");
    assert!(matches!(
        storage.prepare_player_change(&session.id, " \t").await,
        Err(Error::InvalidPlayerCharacter)
    ));
    assert!(
        storage
            .prepare_player_change(&session.id, " 嘉祥 ")
            .await
            .unwrap()
            .is_none()
    );
    let first = storage
        .prepare_player_change(&session.id, " 巧克力 ")
        .await
        .unwrap()
        .unwrap();
    let stale = storage
        .prepare_player_change(&session.id, "时雨")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        storage.boundary(&session.id).await.unwrap(),
        session.boundary()
    );
    first.apply().await.unwrap();
    assert!(matches!(
        stale.apply().await,
        Err(Error::ConcurrentTurnConflict)
    ));
    let changed = storage.get_session(&session.id).await.unwrap();
    assert_eq!(changed.player_character, "巧克力");
    assert_eq!(changed.context_revision, session.context_revision + 1);
}

#[tokio::test]
async fn summaries_use_stored_titles_and_distinguish_current_and_fork_heads() {
    let storage = Storage::open_in_memory().await.unwrap();
    let (root, _owner) = storage
        .create_owned_session_from_scene_with_documents(
            SceneRecord {
                id: "scene".into(),
                title: "周五清晨".into(),
                initial_time: "2026-09-03T12:00:00Z".into(),
                context: "窗外下雨。".into(),
            },
            "玩家",
            vec![],
        )
        .await
        .unwrap();
    commit_turn(&storage, &root.id, "first", 1, "2026-09-03T12:01:00Z").await;
    let child = storage.fork_at(&root.id, Some("first")).await.unwrap();
    let opening = storage.fork_at(&root.id, None).await.unwrap();
    commit_turn(&storage, &child.id, "second", 2, "2026-09-03T12:02:00Z").await;

    let rows = storage.list_session_summaries().await.unwrap();
    let sessions = storage.list_sessions().await.unwrap();
    assert_eq!(
        rows.iter().map(|r| &r.session).collect::<Vec<_>>(),
        sessions.iter().collect::<Vec<_>>()
    );
    assert!(
        rows.iter()
            .all(|r| r.scene_title.as_deref() == Some("周五清晨"))
    );
    let find = |id: &str| rows.iter().find(|r| r.session.id == id).unwrap();
    let original = find(&root.id);
    assert_eq!((original.turn_count, original.fork_turn), (1, None));
    let branch = find(&child.id);
    assert_eq!((branch.turn_count, branch.fork_turn), (2, Some(1)));
    assert_eq!(branch.time, "2026-09-03T12:02:00Z");
    let start = find(&opening.id);
    assert_eq!((start.turn_count, start.fork_turn), (0, Some(0)));
    assert_eq!(start.time, "2026-09-03T12:00:00Z");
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
