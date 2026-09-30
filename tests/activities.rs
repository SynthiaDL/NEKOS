use nekos::activities::*;
use rand::{SeedableRng, rngs::StdRng};

fn catalog() -> ActivityCatalog {
    let c: ActivityCatalog =
        serde_json::from_str(include_str!("../prompts/activity-motives.json")).unwrap();
    c.validate().unwrap();
    c
}

#[test]
fn existing_activity_snapshots_start_with_empty_focus_history() {
    let mut old = serde_json::to_value(ActivityState::default()).unwrap();
    old.as_object_mut().unwrap().remove("focus_history");
    let state: ActivityState = serde_json::from_value(old).unwrap();
    assert!(state.focus_history.is_empty());
    state.validate(&catalog(), "嘉祥").unwrap();
}

fn sleep(actor: &str, id: &str) -> Activity {
    Activity {
        id: id.into(),
        participants: vec![Participation {
            actor: actor.into(),
            draw_id: None,
            released_at: None,
        }],
        status: ActivityStatus::Active,
        location: "卧室".into(),
        goal: "睡饱".into(),
        phase: "睡眠".into(),
        started_at: "2026-09-06T06:00:00+09:00".into(),
        next_check_at: "2026-09-06T08:00:00+09:00".into(),
        completion_condition: "醒来".into(),
        interruption_condition: "足以唤醒的动静".into(),
        player_dependency: None,
        continuation: "醒来再决定下一件事".into(),
    }
}

#[test]
fn ordinary_life_is_available_to_every_npc_and_roll_is_replayable() {
    let c = catalog();
    assert_eq!(
        c.motives
            .iter()
            .find(|m| m.id == "ordinary_life")
            .unwrap()
            .weight,
        1
    );
    let mut rng = StdRng::seed_from_u64(1);
    for actor in &c.characters {
        let draw = c
            .draw(actor, &["ordinary_life".into()], actor.clone(), &mut rng)
            .unwrap();
        assert_eq!(draw.selected, "ordinary_life");
        let restored: Draw = serde_json::from_str(&serde_json::to_string(&draw).unwrap()).unwrap();
        assert_eq!(draw, restored);
    }
    assert!(
        c.draw(
            "香草",
            &["ordinary_life".into(), "shigure_closeness".into()],
            "bad".into(),
            &mut rng
        )
        .is_err()
    );
}

#[test]
fn ongoing_and_waiting_activities_do_not_redraw() {
    let c = catalog();
    let mut state = ActivityState::default();
    state.activities.push(sleep("香草", "sleep"));
    let mut rng = StdRng::seed_from_u64(1);
    let draw = c
        .draw("香草", &["ordinary_life".into()], "draw".into(), &mut rng)
        .unwrap();
    assert!(state.record_draw(draw.clone()).is_err());
    state.activities[0].status = ActivityStatus::Waiting;
    assert!(state.record_draw(draw.clone()).is_err());
    state.activities[0].status = ActivityStatus::Completed;
    state.record_draw(draw.clone()).unwrap();
    let mut second = draw;
    second.id = "second".into();
    assert!(state.record_draw(second).is_err()); // unconsumed draw survives planning retries
}

#[test]
fn checkpoints_are_ordered_and_do_not_automatically_complete_actions() {
    let mut state = ActivityState::default();
    state.activities.push(sleep("香草", "later"));
    let mut earlier = sleep("巧克力", "earlier");
    earlier.next_check_at = "2026-09-06T07:00:00+09:00".into();
    earlier.player_dependency = Some("等待嘉祥回应邀请".into());
    earlier.status = ActivityStatus::Waiting;
    state.activities.push(earlier);
    let before = state.clone();
    let due = state.due("2026-09-06T08:00:00+09:00").unwrap();
    assert_eq!(
        due.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
        vec!["earlier", "later"]
    );
    assert_eq!(state, before);
}

#[test]
fn shared_activity_occupies_both_npcs_but_not_the_player() {
    let c = catalog();
    let mut state = ActivityState::default();
    let mut activity = sleep("香草", "shared");
    activity.participants.push(Participation {
        actor: "巧克力".into(),
        draw_id: None,
        released_at: None,
    });
    state.activities.push(activity);
    state.validate(&c, "嘉祥").unwrap();
    let free = state.free_characters(&c, "嘉祥");
    assert!(!free.contains(&"香草".into()));
    assert!(!free.contains(&"巧克力".into()));
    state.activities.push(sleep("香草", "double-booked"));
    assert!(state.validate(&c, "嘉祥").is_err());
    state.activities.pop();
    assert!(state.validate(&c, "香草").is_err());
}

#[test]
fn configuration_excludes_voice_only_facets_and_has_character_specific_choices() {
    let c = catalog();
    for actor in &c.characters {
        assert!(c.motives.iter().any(|m| m.characters.contains(actor)));
    }
    assert!(!c.motives.iter().any(|m| m.id.contains("dry_humor")));
}

#[test]
fn one_member_can_leave_without_canceling_shared_activity() {
    let c = catalog();
    let mut state = ActivityState::default();
    let mut shared = sleep("香草", "shared");
    shared.participants.push(Participation {
        actor: "巧克力".into(),
        draw_id: None,
        released_at: None,
    });
    state.activities.push(shared.clone());
    shared.participants[1].released_at = Some("2026-09-06T07:00:00+09:00".into());
    let next = state
        .apply_delta(
            &ActivityDelta {
                at: "2026-09-06T07:00:00+09:00".into(),
                changes: vec![ActivityChange {
                    activity: shared,
                    reason: "巧克力提前醒来离开，香草仍睡".into(),
                }],
                events: vec![],
            },
            &c,
            "嘉祥",
            false,
        )
        .unwrap();
    assert!(next.free_characters(&c, "嘉祥").contains(&"巧克力".into()));
    assert!(!next.free_characters(&c, "嘉祥").contains(&"香草".into()));
}

#[test]
fn omitted_activity_survives_and_world_event_must_not_be_future_history() {
    let c = catalog();
    let mut state = ActivityState::default();
    state.activities.push(sleep("香草", "sleep"));
    let mut delta = ActivityDelta {
        at: "2026-09-06T07:00:00+09:00".into(),
        changes: vec![],
        events: vec![],
    };
    let next = state.apply_delta(&delta, &c, "嘉祥", false).unwrap();
    assert_eq!(next.activities, state.activities);
    delta.events.push(WorldEvent {
        id: "event".into(),
        at: "2026-09-06T08:00:00+09:00".into(),
        activity_id: None,
        fact: "红豆醒了".into(),
        known_by: vec!["红豆".into()],
        observable_cue: None,
    });
    assert!(state.apply_delta(&delta, &c, "嘉祥", false).is_err());
    delta.events[0].at.clone_from(&delta.at);
    assert!(state.apply_delta(&delta, &c, "嘉祥", false).is_ok());
}
