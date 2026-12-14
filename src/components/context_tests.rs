use super::HistoryPolicy;
use serde_json::json;

#[test]
fn history_policy_rejects_invalid_values_without_untagged_enum_leaks() {
    assert_eq!(
        serde_json::from_value::<HistoryPolicy>(json!("full")).unwrap(),
        HistoryPolicy::full()
    );
    assert!(HistoryPolicy::full().is_full());
    let compact = serde_json::from_value::<HistoryPolicy>(json!({
        "compaction_limit": 60000,
        "retain_turns": 8
    }))
    .unwrap();
    assert_eq!(compact, HistoryPolicy::compact(60000, 8).unwrap());
    assert!(!compact.is_full());
    assert_eq!(compact.compaction_limit(), Some(60000));
    assert_eq!(compact.retain_turns(), Some(8));
    assert!(HistoryPolicy::compact(512, 8).is_err());
    assert!(HistoryPolicy::compact(60000, 0).is_err());
    assert!(HistoryPolicy::compact(60000, 1001).is_err());
    for bad in [
        json!(0),
        json!(8),
        json!("recent"),
        json!(false),
        json!({"compaction_limit": 512, "retain_turns": 8}),
        json!({"compaction_limit": 60000, "retain_turns": 0}),
        json!({"compaction_limit": 60000, "retain_turns": 1001}),
        json!({"compaction_limit": 60000}),
        json!({"retain_turns": 8}),
        json!({"compaction_limit": 60000, "retain_turns": 8, "extra": true}),
    ] {
        let err = serde_json::from_value::<HistoryPolicy>(bad.clone())
            .unwrap_err()
            .to_string();
        assert!(!err.contains("untagged enum"), "unexpected error for {bad}: {err}");
    }
}

#[test]
fn recent_slice_and_story_context_turn_helpers_cover_boundaries() {
    use super::{StoryContext, TranscriptTurn, recent_slice, render_history_entries};
    use nekos_contracts::persistence::{ArchivedTurn, Session};

    assert_eq!(recent_slice::<i32>(&[], 0), &[] as &[i32]);
    assert_eq!(recent_slice::<i32>(&[], 5), &[] as &[i32]);
    assert_eq!(recent_slice(&[1, 2, 3], 0), &[] as &[i32]);
    assert_eq!(recent_slice(&[1, 2, 3], 2), &[2, 3]);
    assert_eq!(recent_slice(&[1, 2, 3], 3), &[1, 2, 3]);
    assert_eq!(recent_slice(&[1, 2, 3], 10), &[1, 2, 3]);

    let session: Session = serde_json::from_value(json!({
        "id": "s",
        "player_character": "p",
        "scene_id": null,
        "parent_session_id": null,
        "parent_session_last_turn_id": null,
        "last_turn_id": null,
        "context_revision": 0
    }))
    .unwrap();
    let mut ctx = StoryContext {
        session,
        scene_context: String::new(),
        current_time: "2026-10-01T08:00:00Z".into(),
        transcript: vec![],
    };
    assert_eq!(ctx.next_turn_sequence(), 1);
    assert_eq!(ctx.next_turn_number(), 1);
    assert!(ctx.committed_evidence().unwrap().is_empty());

    ctx.transcript.push(TranscriptTurn {
        turn: ArchivedTurn {
            id: "t1".into(),
            session_id: "s".into(),
            parent_turn_id: None,
            request_id: "r1".into(),
            turn_sequence: 1,
            user_input: "u1".into(),
            end_time: "2026-10-01T08:05:00Z".into(),
        },
        narrative: "n1".into(),
    });
    assert_eq!(ctx.next_turn_sequence(), 2);
    assert_eq!(ctx.next_turn_number(), 2);
    assert_eq!(ctx.committed_evidence().unwrap(), vec![(1, "n1")]);
    let entries = render_history_entries(&ctx);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, "t1");
    let rendered = entries[0].messages[0].parts[0]["text"].as_str().unwrap();
    assert!(rendered.contains("### Turn 1 | 时间：2026-10-01T08:05:00Z"));
}
