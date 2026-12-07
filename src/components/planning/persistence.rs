//! Planning owns the encoding and validation of committed planning-state documents.
use crate::components::persistence::Result;
use crate::components::planning::state::{
    CheckedPlanningState, PlanningState, StoredPlanningState,
};
use nekos_contracts::persistence::{Boundary, Document};
use nekos_storage::Storage;
use std::collections::BTreeMap;

pub const PLANNING: &str = "nekos.planning";

pub fn planning_document(state: &CheckedPlanningState) -> Result<Document> {
    Ok(Document::encode(PLANNING, PlanningState::VERSION, state)?)
}

fn decode_planning_document(document: Option<Document>) -> Result<CheckedPlanningState> {
    let document = document.ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
    let (_, version, payload) = document.into_parts();
    if version != PlanningState::VERSION {
        return Err(crate::components::error::Error::IncompatiblePlanningState.into());
    }
    let payload = payload.ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
    if payload.get("version").and_then(serde_json::Value::as_u64) != Some(u64::from(version)) {
        return Err(crate::components::error::Error::IncompatiblePlanningState.into());
    }
    StoredPlanningState::decode(&serde_json::to_string(&payload)?).map_err(Into::into)
}

pub async fn planning_state(
    storage: &Storage,
    boundary: &Boundary,
) -> Result<CheckedPlanningState> {
    let document = storage.document_at(boundary, PLANNING).await?;
    decode_planning_document(document)
}

/// Resolve historical `PlanningState` snapshots at `target_indices` along `transcript_turn_ids`
/// using batched inheritance lookups and decoding only the effective selected targets.
pub async fn planning_states_at_turns(
    storage: &Storage,
    boundary: &Boundary,
    transcript_turn_ids: &[String],
    target_indices: &[usize],
) -> Result<BTreeMap<usize, CheckedPlanningState>> {
    let documents = storage
        .inherited_documents_at_turns(boundary, transcript_turn_ids, target_indices, PLANNING)
        .await?;
    let mut states = BTreeMap::new();
    for (index, document) in documents {
        states.insert(index, decode_planning_document(document)?);
    }
    Ok(states)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nekos_contracts::persistence::{AttemptKind, CheckedGenerationAttempt, CommitBatch};

    fn state_at_time(time: &str) -> CheckedPlanningState {
        let mut state = StoredPlanningState::initial().into_state();
        state.through_time = Some(time.into());
        StoredPlanningState::new(state).check().unwrap()
    }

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
    async fn planning_states_at_turns_matches_per_turn_reads_across_sparse_writes_overwrites_and_tombstones() {
        let storage = Storage::open_in_memory().await.unwrap();
        let init = state_at_time("2026-09-03T12:00:00+09:00");
        let s2 = state_at_time("2026-09-03T12:02:00+09:00");
        let s5 = state_at_time("2026-09-03T12:05:00+09:00");

        let session = storage
            .create_session_with_documents(
                "2026-09-03T12:00:00+09:00",
                "嘉祥",
                vec![planning_document(&init).unwrap()],
            )
            .await
            .unwrap();

        // t1: inherits initial
        commit_turn(&storage, &session.id, "t1", 1, vec![]).await;
        // t2: writes s2
        commit_turn(
            &storage,
            &session.id,
            "t2",
            2,
            vec![planning_document(&s2).unwrap()],
        )
        .await;
        // t3: inherits s2
        commit_turn(&storage, &session.id, "t3", 3, vec![]).await;
        // t4: tombstone terminates inheritance
        commit_turn(
            &storage,
            &session.id,
            "t4",
            4,
            vec![Document::deleted(PLANNING).unwrap()],
        )
        .await;
        // t5: overwrites after tombstone with s5
        commit_turn(
            &storage,
            &session.id,
            "t5",
            5,
            vec![planning_document(&s5).unwrap()],
        )
        .await;
        // t6: inherits s5
        commit_turn(&storage, &session.id, "t6", 6, vec![]).await;

        let boundary = storage.boundary(&session.id).await.unwrap();
        let chain: Vec<String> = (1..=6).map(|n| format!("t{n}")).collect();

        // All non-tombstoned turns must match per-turn planning_state exactly.
        let valid_targets = [0usize, 1, 2, 4, 5];
        let batched = planning_states_at_turns(&storage, &boundary, &chain, &valid_targets)
            .await
            .unwrap();
        for &idx in &valid_targets {
            let mut single_boundary = boundary.clone();
            single_boundary.head = Some(chain[idx].clone());
            let single = planning_state(&storage, &single_boundary).await.unwrap();
            assert_eq!(batched[&idx], single, "mismatch at index {idx}");
        }
        assert_eq!(batched[&0], init);
        assert_eq!(batched[&1], s2);
        assert_eq!(batched[&2], s2);
        assert_eq!(batched[&4], s5);
        assert_eq!(batched[&5], s5);

        // Tombstoned turn must fail with IncompatiblePlanningState, matching per-turn planning_state.
        let mut tomb_boundary = boundary.clone();
        tomb_boundary.head = Some("t4".into());
        assert!(planning_state(&storage, &tomb_boundary).await.is_err());
        assert!(
            planning_states_at_turns(&storage, &boundary, &chain, &[3])
                .await
                .is_err()
        );
    }
}
