use super::*;
use serde_json::{Value, json};

fn fixture() -> Value {
    serde_json::from_str(include_str!("../../../tests/fixtures/drama-comedy-input.json")).unwrap()
}

#[test]
fn escalation_fixture_cannot_inject_a_decision_or_a_retired_task() {
    for task in [
        json!({"id":"tea-hook","detail":"桌上的红茶糖"}),
        json!({"selections":[],"direction_id":"fixture"}),
        {
            let mut task = fixture()["task"].clone();
            task["allowed_decisions"] = json!(["escalate"]);
            task
        },
    ] {
        let mut wire = fixture();
        wire["task"] = task;
        assert!(serde_json::from_value::<EscalationInput>(wire).is_err());
    }
}

#[test]
fn escalation_requires_committed_history_and_an_available_core_npc() {
    let config = nekos::components::planning::config::file::load_drama_config(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/config/planning.toml"),
    )
    .unwrap()
    .unwrap();
    let settings = &config.event_designer().comedy_escalation;
    for (field, bad, expected) in [
        ("/task/actors", json!(["桂"]), "core NPC"),
        ("/task/actors", json!(["嘉祥"]), "core NPC"),
        ("/task/actors", json!(["巧克力", "巧克力"]), "core NPC"),
        ("/task/prior_beats", json!([]), "active gag"),
        (
            "/task/prior_beats",
            json!(vec!["played"; settings.hard_max_beats]),
            "active gag",
        ),
        ("/task/premise", json!(" "), "active gag"),
        ("/committed_turns", json!([]), "committed turns"),
        ("/current_time", json!("invalid"), "current_time"),
    ] {
        let mut input = fixture();
        *input.pointer_mut(field).unwrap() = bad;
        let err = serde_json::from_value::<EscalationInput>(input)
            .unwrap()
            .check(settings)
            .unwrap_err();
        assert!(err.to_string().contains(expected), "{field}: {err}");
    }
}
