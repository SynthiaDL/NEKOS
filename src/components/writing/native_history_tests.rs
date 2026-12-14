use super::*;
use crate::components::context::TranscriptTurn;
use nekos_contracts::persistence::ArchivedTurn;
#[test]
fn committed_replay_strips_attempt_signatures_and_falls_back_to_archived_narrative() {
    let entry = |id: &str| TranscriptTurn {
        turn: ArchivedTurn {
            id: id.into(),
            session_id: "session".into(),
            parent_turn_id: None,
            request_id: "request".into(),
            turn_sequence: 1,
            user_input: "player".into(),
            end_time: "time".into(),
        },
        narrative: format!("archived {id}"),
    };
    let mut native = ModelContent::model_text("native first");
    native.parts[0]["thoughtSignature"] = "attempt-only".into();
    let history = committed_writer_history(
        &[entry("first"), entry("second")],
        std::collections::BTreeMap::from([("first".into(), native)]),
    );
    assert_eq!(history.len(), 4);
    assert_eq!(history[1], ModelContent::model_text("native first"));
    assert_eq!(history[3], ModelContent::model_text("archived second"));
    assert!(
        history[0].parts[0]["text"]
            .as_str()
            .unwrap()
            .contains("player")
    );
}

#[test]
fn append_committed_turn_for_model_matches_model_and_strips_signatures() {
    let mut native = ModelContent::model_text("native reply");
    native.parts[0]["thoughtSignature"] = "attempt-only".into();

    let mut matching = Vec::new();
    append_committed_turn_for_model(
        &mut matching,
        "draft-model",
        "player-1",
        "t1",
        "archived-1",
        "draft-model",
        native.clone(),
    );
    assert_eq!(matching.len(), 2);
    assert_eq!(matching[0], committed_user_message("player-1", "t1"));
    assert_eq!(matching[1], ModelContent::model_text("native reply"));

    let mut mismatched = Vec::new();
    append_committed_turn_for_model(
        &mut mismatched,
        "draft-model",
        "player-2",
        "t2",
        "archived-2",
        "revision-model",
        native,
    );
    assert_eq!(mismatched.len(), 2);
    assert_eq!(mismatched[0], committed_user_message("player-2", "t2"));
    assert_eq!(mismatched[1], ModelContent::model_text("archived-2"));
}

#[test]
fn extend_committed_history_appends_user_message_and_stripped_response() {
    let mut native = ModelContent::model_text("native tail");
    native.parts[0]["thoughtSignature"] = "attempt-only".into();
    let extended = extend_committed_history(
        vec![ModelContent::user_text("prefix")],
        "player-in",
        "2026-09-03T12:05:00+09:00",
        native,
    );
    assert_eq!(extended.len(), 3);
    assert_eq!(extended[0], ModelContent::user_text("prefix"));
    assert_eq!(
        extended[1],
        committed_user_message("player-in", "2026-09-03T12:05:00+09:00")
    );
    assert_eq!(extended[2], ModelContent::model_text("native tail"));
}
