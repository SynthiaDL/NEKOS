use super::*;
use serde_json::json;

#[test]
fn document_wire_check_and_consumption_preserve_payloads() {
    use crate::state::Unchecked;
    let wire = json!({"kind": "example", "version": 2, "payload": {"value": 7}});
    let checked = serde_json::from_value::<Document<Unchecked>>(wire.clone())
        .unwrap()
        .check()
        .unwrap();
    assert_eq!(serde_json::to_value(&checked).unwrap(), wire);
    assert_eq!(checked.decode::<Value>(2).unwrap(), json!({"value": 7}));
    assert_eq!(
        checked.into_parts(),
        ("example".into(), 2, Some(json!({"value": 7})))
    );
    assert!(Document::new(String::new(), 1, None).check().is_err());
    assert!(Document::new("example".into(), 0, None).check().is_err());
    let null = Document::new("example".into(), 1, Some(Value::Null))
        .check()
        .unwrap();
    assert_eq!(null.decode::<Value>(1).unwrap(), Value::Null);
    let deleted = Document::deleted("example").unwrap();
    assert!(deleted.payload().is_none());
    assert!(deleted.decode::<Value>(1).is_err());
}

#[test]
fn attempt_wire_rejects_inconsistent_status_and_preserves_valid_shape() {
    let wire = json!({
        "id": "a",
        "session_id": "s",
        "request_id": "r",
        "parent_turn_id": null,
        "kind": "turn",
        "status": "failed",
        "error": "failure",
        "linked_turn_id": null,
        "created_at": 100,
        "finished_at": 200
    });
    let attempt = serde_json::from_value::<GenerationAttempt>(wire.clone())
        .unwrap()
        .check()
        .unwrap();
    assert_eq!(attempt.kind, AttemptKind::Turn);
    assert_eq!(
        attempt.status,
        AttemptStatus::Failed {
            error: "failure".into()
        }
    );
    assert_eq!(attempt.linked_turn_id, None);
    assert_eq!(serde_json::to_value(attempt).unwrap(), wire);

    let completed = json!({
        "id": "a",
        "session_id": "s",
        "request_id": "r",
        "parent_turn_id": "t0",
        "kind": "turn",
        "status": "completed",
        "error": null,
        "linked_turn_id": "t1",
        "created_at": 100,
        "finished_at": 200
    });
    let decoded = serde_json::from_value::<GenerationAttempt>(completed.clone())
        .unwrap()
        .check()
        .unwrap();
    assert_eq!(decoded.kind, AttemptKind::Turn);
    assert_eq!(decoded.linked_turn_id.as_deref(), Some("t1"));
    assert_eq!(serde_json::to_value(decoded).unwrap(), completed);

    let duplicate = json!({
        "id": "a2",
        "session_id": "s",
        "request_id": "r",
        "parent_turn_id": "t0",
        "kind": "turn",
        "status": "duplicate",
        "error": null,
        "linked_turn_id": "t1",
        "created_at": 100,
        "finished_at": 200
    });
    let decoded_dup = serde_json::from_value::<GenerationAttempt>(duplicate.clone())
        .unwrap()
        .check()
        .unwrap();
    assert_eq!(decoded_dup.kind, AttemptKind::Turn);
    assert_eq!(decoded_dup.status, AttemptStatus::Duplicate);
    assert_eq!(decoded_dup.linked_turn_id.as_deref(), Some("t1"));
    assert_eq!(serde_json::to_value(decoded_dup).unwrap(), duplicate);

    let cancelled = json!({
        "id": "a3",
        "session_id": "s",
        "request_id": "r",
        "parent_turn_id": "t0",
        "kind": "turn",
        "status": "cancelled",
        "error": null,
        "linked_turn_id": null,
        "created_at": 100,
        "finished_at": 150
    });
    let decoded_cancelled = serde_json::from_value::<GenerationAttempt>(cancelled.clone())
        .unwrap()
        .check()
        .unwrap();
    assert_eq!(decoded_cancelled.kind, AttemptKind::Turn);
    assert_eq!(decoded_cancelled.status, AttemptStatus::Cancelled);
    assert_eq!(decoded_cancelled.linked_turn_id, None);
    assert_eq!(serde_json::to_value(decoded_cancelled).unwrap(), cancelled);

    for (status, error) in [
        ("running", json!(null)),
        ("completed", json!(null)),
        ("cancelled", json!(null)),
        ("failed", json!("failure")),
    ] {
        let options_wire = json!({
            "id": "opt",
            "session_id": "s",
            "request_id": "r",
            "parent_turn_id": null,
            "kind": "options",
            "status": status,
            "error": error,
            "linked_turn_id": null,
            "created_at": 100,
            "finished_at": null
        });
        let decoded_options = serde_json::from_value::<GenerationAttempt>(options_wire.clone())
            .unwrap()
            .check()
            .unwrap();
        assert_eq!(decoded_options.kind, AttemptKind::Options);
        assert_eq!(decoded_options.linked_turn_id, None);
        assert_eq!(serde_json::to_value(decoded_options).unwrap(), options_wire);
    }

    for (kind, status, error, linked_turn_id) in [
        ("unknown", "running", json!(null), json!(null)),
        ("turn", "running", json!("failure"), json!(null)),
        ("turn", "completed", json!("failure"), json!("t1")),
        ("turn", "duplicate", json!("failure"), json!("t1")),
        ("turn", "failed", json!(null), json!(null)),
        ("turn", "unknown", json!(null), json!(null)),
        ("turn", "running", json!(null), json!("t1")),
        ("turn", "failed", json!("failure"), json!("t1")),
        ("turn", "completed", json!(null), json!(null)),
        ("turn", "duplicate", json!(null), json!(null)),
        ("turn", "completed", json!(null), json!("")),
        ("turn", "duplicate", json!(null), json!("   ")),
        ("turn", "cancelled", json!("failure"), json!(null)),
        ("turn", "cancelled", json!(null), json!("t1")),
        ("options", "duplicate", json!(null), json!(null)),
        ("options", "duplicate", json!(null), json!("t1")),
        ("options", "running", json!(null), json!("t1")),
        ("options", "completed", json!(null), json!("t1")),
        ("options", "completed", json!(null), json!("")),
        ("options", "cancelled", json!(null), json!("t1")),
        ("options", "failed", json!("failure"), json!("t1")),
        ("options", "running", json!("failure"), json!(null)),
        ("options", "completed", json!("failure"), json!(null)),
        ("options", "failed", json!(null), json!(null)),
    ] {
        let mut invalid = wire.clone();
        invalid["kind"] = json!(kind);
        invalid["status"] = json!(status);
        invalid["error"] = error;
        invalid["linked_turn_id"] = linked_turn_id.clone();
        assert!(
            serde_json::from_value::<GenerationAttempt>(invalid)
                .ok()
                .and_then(|a| a.check().ok())
                .is_none(),
            "expected ({kind}, {status}, {linked_turn_id:?}) to fail"
        );
    }

    assert_eq!("turn".parse::<AttemptKind>().unwrap(), AttemptKind::Turn);
    assert_eq!(
        "options".parse::<AttemptKind>().unwrap(),
        AttemptKind::Options
    );
    assert_eq!(AttemptKind::Turn.to_string(), "turn");
    assert_eq!(AttemptKind::Options.to_string(), "options");
    assert!("other".parse::<AttemptKind>().is_err());
}

#[test]
fn session_wire_supports_empty_fork_and_rejects_orphan_head() {
    let wire = json!({"id":"s","player_character":"p","scene_id":null,"parent_session_id":"parent","parent_session_last_turn_id":null,"last_turn_id":null,"context_revision":0});
    let session: Session = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(
        session.fork_origin,
        Some(ForkOrigin {
            session_id: "parent".into(),
            head: None
        })
    );
    assert_eq!(serde_json::to_value(session).unwrap(), wire);
    let mut invalid = wire;
    invalid["parent_session_id"] = json!(null);
    invalid["parent_session_last_turn_id"] = json!("turn");
    assert!(serde_json::from_value::<Session>(invalid).is_err());
}

#[test]
fn fork_origin_branch_key_and_turn_number_handle_boundaries() {
    assert_eq!(ForkOrigin::decode(None, None).unwrap(), None);
    assert_eq!(ForkOrigin::encode(None), (None::<&str>, None::<&str>));
    let initial = ForkOrigin {
        session_id: "root".into(),
        head: None,
    };
    assert_eq!(ForkOrigin::encode(Some(&initial)), (Some("root"), None));
    assert_eq!(
        ForkOrigin::decode(Some("root".into()), None).unwrap(),
        Some(initial)
    );
    let branched = ForkOrigin {
        session_id: "root".into(),
        head: Some("t2".into()),
    };
    assert_eq!(
        ForkOrigin::encode(Some(&branched)),
        (Some("root"), Some("t2"))
    );
    assert_eq!(
        ForkOrigin::decode(Some("root".into()), Some("t2".into())).unwrap(),
        Some(branched)
    );
    assert!(ForkOrigin::decode(None, Some("t2".into())).is_err());

    let mut session: Session = serde_json::from_value(json!({
        "id": "s",
        "player_character": "p",
        "scene_id": null,
        "parent_session_id": null,
        "parent_session_last_turn_id": null,
        "last_turn_id": null,
        "context_revision": 0
    }))
    .unwrap();
    assert_eq!(session.branch_sampling_key("root"), "root:initial");
    session.last_turn_id = Some("turn-3".into());
    assert_eq!(session.branch_sampling_key("root"), "root:turn-3");

    let turn = ArchivedTurn {
        id: "t1".into(),
        session_id: "s".into(),
        parent_turn_id: None,
        request_id: "r1".into(),
        turn_sequence: 7,
        user_input: "hi".into(),
        end_time: "2026-10-01T08:00:00Z".into(),
    };
    assert_eq!(turn.turn_number().unwrap(), 7);
}
