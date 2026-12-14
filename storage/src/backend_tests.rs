use super::*;
use nekos_contracts::backend::{Authority, ConversationState};

#[tokio::test]
async fn backend_conversation_round_trip() {
    let storage = Storage::open_in_memory().await.unwrap();
    let conversation = BackendConversation {
        owner_id: "owner-1".into(),
        key: "scope-1".into(),
        backend: "claude-cli".into(),
        model: "sonnet".into(),
        authority: Authority {
            session_id: "session-1".into(),
            lane: "writer".into(),
            context_revision: 3,
            parent_turn_id: Some("turn-2".into()),
            attempt_id: Some("attempt-1".into()),
            request_id: "req-1".into(),
            committed_turn_ids: vec!["turn-1".into(), "turn-2".into()],
        },
        invocation_id: "inv-1".into(),
        fingerprint: "fp-1".into(),
        backend_identity: "id-1".into(),
        handle: Some("handle-1".into()),
        state: ConversationState::Pending,
        anchor_entry_id: Some("entry-1".into()),
        synced_entry_ids: vec!["entry-1".into(), "entry-2".into()],
        history_count: 2,
        history_digest: "digest-1".into(),
        calls: 4,
        compaction_generation: 1,
        last_input_tokens: Some(42_000),
        last_used_at: Some(1_764_640_000),
    };
    storage
        .save_backend_conversation(conversation.clone())
        .await
        .unwrap();
    let loaded = storage
        .backend_conversation("scope-1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(loaded.anchor_entry_id, conversation.anchor_entry_id);
    assert_eq!(loaded.synced_entry_ids, conversation.synced_entry_ids);
    assert_eq!(
        loaded.compaction_generation,
        conversation.compaction_generation
    );
    assert_eq!(loaded.last_used_at, conversation.last_used_at);
    assert_eq!(
        storage
            .backend_conversations_for_attempt("attempt-1")
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        storage
            .backend_conversations_for_session("session-1")
            .await
            .unwrap()
            .len(),
        1
    );
}
