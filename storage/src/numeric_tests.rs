//! Corrupt persisted integers must fail at the storage decoding boundary.
use super::Storage;
use nekos_contracts::backend::CacheStrategyKind;
use nekos_contracts::persistence::{CheckedGenerationAttempt, GenerationStage};
use tokio_rusqlite::rusqlite;

#[tokio::test]
async fn stage_integers_reject_negative_and_overflowing_values() {
    let storage = Storage::open(":memory:").await.unwrap();
    let session = storage
        .create_session_with_documents("2026-01-01T00:00:00Z", "player", vec![])
        .await
        .unwrap();
    storage
        .start_attempt(CheckedGenerationAttempt::running(
            "attempt".into(),
            session.id,
            "request".into(),
            None,
            nekos_contracts::persistence::AttemptKind::Turn,
        ))
        .await
        .unwrap();
    let stage = GenerationStage {
        attempt_id: "attempt".into(),
        stage_index: u32::MAX,
        stage: "stage".into(),
        backend: "provider".into(),
        model: "model".into(),
        input: None,
        output: "output".into(),
        usage: nekos_contracts::Usage::ZERO,
        duration_ms: u64::try_from(i64::MAX).unwrap(),
        request_attempts: u32::MAX,
        retry_wait_ms: u64::try_from(i64::MAX).unwrap(),
        cli_version: Some("cli 1.0".into()),
        instructions_bytes: Some(u64::try_from(i64::MAX).unwrap()),
        session_reused: Some(true),
        cache_strategy: Some(CacheStrategyKind::ExplicitCrossSession),
        prefix_cache_key: Some("prefix-key".into()),
        compacted: Some(true),
        physical_input_tokens: Some(u64::try_from(i64::MAX).unwrap()),
        context_window: Some(u64::try_from(i64::MAX).unwrap()),
    };
    storage.record_stage(stage.clone()).await.unwrap();
    assert_eq!(
        storage.stages("attempt").await.unwrap(),
        vec![stage.clone()]
    );
    for (column, invalid) in [
        ("stage_index", -1),
        ("stage_index", i64::from(u32::MAX) + 1),
        ("duration_ms", -1),
        ("request_attempts", -1),
        ("request_attempts", i64::from(u32::MAX) + 1),
        ("retry_wait_ms", -1),
        ("instructions_bytes", -1),
        ("session_reused", -1),
        ("session_reused", 2),
        ("compacted", -1),
        ("compacted", 2),
        ("physical_input_tokens", -1),
        ("context_window", -1),
    ] {
        storage
            .connection
            .call(move |db| {
                db.execute(
                    &format!("UPDATE generation_stages SET {column} = ?1"),
                    [invalid],
                )?;
                Ok::<(), rusqlite::Error>(())
            })
            .await
            .unwrap();
        let error = storage.stages("attempt").await.unwrap_err();
        assert!(
            matches!(error, crate::Error::Database(_)),
            "{column}: {error}"
        );
        storage
            .connection
            .call(|db| {
                db.execute("DELETE FROM generation_stages", [])?;
                Ok::<(), rusqlite::Error>(())
            })
            .await
            .unwrap();
        storage.record_stage(stage.clone()).await.unwrap();
    }

    storage
        .connection
        .call(|db| {
            db.execute(
                "UPDATE generation_stages SET cache_strategy = 'unknown_strategy'",
                [],
            )?;
            Ok::<(), rusqlite::Error>(())
        })
        .await
        .unwrap();
    let error = storage.stages("attempt").await.unwrap_err();
    assert!(
        matches!(error, crate::Error::Database(_)),
        "cache_strategy: {error}"
    );
}

#[tokio::test]
async fn session_revision_and_history_reject_negative_values() {
    let storage = Storage::open(":memory:").await.unwrap();
    let session = storage
        .create_session_with_documents("2026-01-01T00:00:00Z", "player", vec![])
        .await
        .unwrap();
    let id = session.id.clone();
    storage.connection.call(move |db| {
        db.execute("UPDATE sessions SET context_revision = -1 WHERE id = ?1", [&id])?;
        // Simulate corrupt/externally written data bypassing the positive-turn CHECK.
        db.execute_batch("PRAGMA ignore_check_constraints = ON")?;
        db.execute("INSERT INTO turns(id, session_id, request_id, turn_sequence, user_input, end_time, usage_json)
                    VALUES ('turn', ?1, 'request', -1, 'input', '2026-01-01T00:00:00Z', '{}')", rusqlite::params![id])?;
        db.execute_batch("PRAGMA ignore_check_constraints = OFF")?;
        Ok::<(), rusqlite::Error>(())
    }).await.unwrap();
    assert!(matches!(
        storage.get_session(&session.id).await,
        Err(crate::Error::Database(_))
    ));
    assert!(matches!(
        storage.history_from_head(Some("turn".into()), None).await,
        Err(crate::Error::Database(_))
    ));
}

#[tokio::test]
async fn insert_stage_rejects_overflowing_metadata_while_saturating_durations() {
    let storage = Storage::open(":memory:").await.unwrap();
    let session = storage
        .create_session_with_documents("2026-01-01T00:00:00Z", "player", vec![])
        .await
        .unwrap();
    storage
        .start_attempt(CheckedGenerationAttempt::running(
            "attempt".into(),
            session.id,
            "request".into(),
            None,
            nekos_contracts::persistence::AttemptKind::Turn,
        ))
        .await
        .unwrap();

    let base_stage = GenerationStage {
        attempt_id: "attempt".into(),
        stage_index: 0,
        stage: "stage".into(),
        backend: "provider".into(),
        model: "model".into(),
        input: None,
        output: "output".into(),
        usage: nekos_contracts::Usage::ZERO,
        duration_ms: u64::MAX,
        request_attempts: 1,
        retry_wait_ms: u64::MAX,
        cli_version: None,
        instructions_bytes: Some(100),
        session_reused: Some(false),
        cache_strategy: Some(CacheStrategyKind::ExplicitCrossSession),
        prefix_cache_key: None,
        compacted: Some(false),
        physical_input_tokens: Some(200),
        context_window: Some(300),
    };

    for (column, mutate) in [
        (
            "instructions_bytes",
            (|s: &mut GenerationStage| s.instructions_bytes = Some(u64::MAX))
                as fn(&mut GenerationStage),
        ),
        ("physical_input_tokens", |s: &mut GenerationStage| {
            s.physical_input_tokens = Some(u64::MAX);
        }),
        ("context_window", |s: &mut GenerationStage| {
            s.context_window = Some(u64::MAX);
        }),
    ] {
        let mut overflowing = base_stage.clone();
        mutate(&mut overflowing);
        let err = storage.record_stage(overflowing).await.unwrap_err();
        assert!(
            matches!(err, crate::Error::Database(_)),
            "{column}: {err}"
        );
        assert!(err.to_string().contains(column), "{column}: {err}");
    }
    assert!(storage.stages("attempt").await.unwrap().is_empty());

    // Diagnostic durations still saturate to i64::MAX on writeback.
    storage.record_stage(base_stage).await.unwrap();
    let stored = storage.stages("attempt").await.unwrap();
    assert_eq!(stored.len(), 1);
    let max_i64 = u64::try_from(i64::MAX).unwrap();
    assert_eq!(stored[0].duration_ms, max_i64);
    assert_eq!(stored[0].retry_wait_ms, max_i64);
}
