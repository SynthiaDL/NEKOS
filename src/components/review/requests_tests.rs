use super::*;
use crate::components::context::TranscriptTurn;
use crate::components::review::AuditId;
use crate::components::review::config::AuditConfig;
use nekos_contracts::persistence::ArchivedTurn;
use nekos_contracts::persistence::Session;

fn checked_with_audits(audits: Vec<AuditConfig>) -> CheckedReviewConfig {
    let mut raw = crate::components::test_config::review();
    raw.audits = audits;
    raw.check().unwrap()
}
fn context() -> StoryContext {
    StoryContext {
        session: Session {
            id: "session".into(),
            player_character: "player".into(),
            scene_id: None,
            fork_origin: None,
            last_turn_id: Some("t2".into()),
            context_revision: 0,
        },
        current_time: "2026-10-20T00:00:00Z".into(),
        scene_context: "scene".into(),
        transcript: (1..=2)
            .map(|n| TranscriptTurn {
                turn: ArchivedTurn {
                    id: format!("t{n}"),
                    session_id: "session".into(),
                    parent_turn_id: None,
                    request_id: format!("r{n}"),
                    turn_sequence: n,
                    user_input: format!("old-input-{n}"),
                    end_time: "2026-10-20T00:00:00Z".into(),
                },
                narrative: format!("old-narrative-{n}"),
            })
            .collect(),
    }
}
#[test]
fn isolated_audit_selects_its_own_history_without_other_capability_configuration() {
    let context = context();
    let draft = crate::components::writing::TurnDraft::new(77, "candidate".into())
        .check("player")
        .unwrap();
    let policy = HistoryPolicy::compact(55_000, 1).unwrap();
    let cont_id = AuditId::new("arbitrary-name").unwrap();
    let general_id = AuditId::new("general-name").unwrap();
    let no_world_id = AuditId::new("no-world-name").unwrap();
    let config = AuditConfig {
        id: cont_id.clone(),
        task: AuditTask::Continuity,
        instructions: "for {{PLAYER_CHARACTER}}".into(),
        task_instructions: String::new(),
        history: policy,
        world: AuditWorldMode::Review,
        prefix_scope: PrefixScope::Private,
    };
    let general = AuditConfig {
        id: general_id.clone(),
        task: AuditTask::General,
        ..config.clone()
    };
    let no_world = AuditConfig {
        id: no_world_id.clone(),
        task: AuditTask::General,
        world: AuditWorldMode::None,
        ..config.clone()
    };
    let checked = checked_with_audits(vec![config, general, no_world]);
    let request = audit_request(
        checked.audit(&cont_id).unwrap(),
        AuditInput {
            context: &context,
            user_input: "new-input",
            draft: &draft,
            world_context_text: "world",
            continuity_timing_text: "\n\n## 本轮计时契约\ntiming-only",
            attempt_id: "a",
            request_id: "r",
        },
    );
    assert_eq!(request.task, AuditTask::Continuity);
    assert_eq!(request.instructions, "for player");
    assert_eq!(
        request.context.kind,
        nekos_inference::ContextKind::Snapshot {
            isolation: SnapshotIsolation::Strict
        }
    );
    assert_eq!(request.context.prefix_scope, PrefixScope::Private);
    assert_eq!(request.context.compaction, policy.compaction_policy());
    assert_eq!(request.context.required_from_entry_id, None);
    assert_eq!(
        request.context.authority.unwrap().committed_turn_ids,
        ["t1", "t2"]
    );
    assert_eq!(
        request
            .context
            .history
            .iter()
            .map(|entry| entry.id.as_str())
            .collect::<Vec<_>>(),
        ["t1", "t2"]
    );
    assert!(
        request.context.history[1].messages[0].parts[0]["text"]
            .as_str()
            .unwrap()
            .contains("old-narrative-2")
    );
    let input = request.context.input.text();
    assert!(input.contains("candidate"));
    assert!(input.contains("world"));
    assert!(input.contains("## 本轮计时契约"));
    assert!(!input.contains("elapsed_minutes"));

    let general_req = audit_request(
        checked.audit(&general_id).unwrap(),
        AuditInput {
            context: &context,
            user_input: "new-input",
            draft: &draft,
            world_context_text: "world",
            continuity_timing_text: "\n\n## 本轮计时契约\ntiming-only",
            attempt_id: "a",
            request_id: "r",
        },
    );
    let general_input = general_req.context.input.text();
    assert!(general_input.contains("world"));
    assert!(!general_input.contains("## 本轮计时契约"));

    let stripped = audit_request(
        checked.audit(&no_world_id).unwrap(),
        AuditInput {
            context: &context,
            user_input: "new-input",
            draft: &draft,
            world_context_text: "world-only-payload",
            continuity_timing_text: "\n\n## 本轮计时契约\ntiming-only",
            attempt_id: "a",
            request_id: "r",
        },
    );
    let stripped_input = stripped.context.input.text();
    assert!(stripped_input.contains("candidate"));
    assert!(!stripped_input.contains("world-only-payload"));
    assert!(!stripped_input.contains("## 本轮计时契约"));
}
#[test]
fn revision_continuity_keeps_world_and_timing_without_empty_anchor_header() {
    let context = context();
    let draft = crate::components::writing::TurnDraft::new(77, "candidate".into())
        .check("player")
        .unwrap();
    let policy = HistoryPolicy::compact(55_000, 1).unwrap();
    let config = SingleReviewConfig {
        instructions: "check".into(),
        task_instructions: String::new(),
        history: policy,
        prefix_scope: PrefixScope::Private,
    };
    let request = continuity_request(
        &config,
        AuditInput {
            context: &context,
            user_input: "new-input",
            draft: &draft,
            world_context_text: "world",
            continuity_timing_text: "\n\n## 本轮计时契约\ntiming-only",
            attempt_id: "a",
            request_id: "r",
        },
    );
    let text = request.context.input.text();
    assert!(!text.contains("## 缓存锚点后的对话记录"));
    assert!(text.starts_with("world"));
    assert!(text.contains("## 本轮计时契约"));
    assert_eq!(
        request.context.kind,
        nekos_inference::ContextKind::Snapshot {
            isolation: SnapshotIsolation::Strict
        }
    );
    assert_eq!(request.context.compaction, policy.compaction_policy());
    assert_eq!(
        request.context.authority.unwrap().committed_turn_ids,
        ["t1", "t2"]
    );
}

#[test]
fn prewarm_targets_cover_shared_review_scopes_repetition_and_expression_tasks() {
    use crate::components::test_config::{load_review, source};

    let mut value = source("review.toml");
    value["expression_tasks"][0]["enabled"] = false.into();
    let checked = load_review(&value).unwrap();
    let targets = review_base_prewarm_targets(&checked, &context(), "req-1").unwrap();
    // Four shared stages, two compact audits and one repetition pass.
    assert_eq!(targets.len(), 7);
    assert!(
        !targets
            .iter()
            .any(|t| t.client == ReviewBaseClientRef::ExpressionTask("argon_expression".into())),
        "disabled argon_expression must not be prewarmed"
    );
    let full_targets: Vec<_> = targets
        .iter()
        .filter(|t| t.context.prefix_scope == PrefixScope::Shared("review_full".into()))
        .collect();
    assert_eq!(full_targets.len(), 4);
    for target in &full_targets {
        assert_eq!(
            target.context.compaction,
            nekos_inference::CompactionPolicy::full()
        );
        assert_eq!(target.context.required_from_entry_id, None);
    }
    let self_ref_target = targets
        .iter()
        .find(|t| t.context.prefix_scope == PrefixScope::Shared("review_self_reference".into()))
        .expect("review_self_reference prewarm target");
    let stable_target = targets
        .iter()
        .find(|t| {
            t.context.prefix_scope == PrefixScope::Shared("review_stable_character".into())
        })
        .expect("review_stable_character prewarm target");
    assert_ne!(
        self_ref_target.request.instructions,
        stable_target.request.instructions
    );
    assert_eq!(
        self_ref_target.context.compaction,
        stable_target.context.compaction
    );
    let rep = targets
        .iter()
        .find(|t| t.client == ReviewBaseClientRef::Repetition)
        .expect("repetition prewarm target");
    assert_eq!(rep.context.prefix_scope, PrefixScope::Private);
    assert_eq!(rep.context.required_from_entry_id.as_deref(), Some("t1"));
    value["expression_tasks"][0]["enabled"] = true.into();
    let enabled_review = load_review(&value).unwrap();
    let enabled_targets =
        review_base_prewarm_targets(&enabled_review, &context(), "req-1").unwrap();
    assert_eq!(enabled_targets.len(), 8);
    let expr = enabled_targets
        .iter()
        .find(|t| t.client == ReviewBaseClientRef::ExpressionTask("argon_expression".into()))
        .expect("argon_expression prewarm target");
    assert_eq!(expr.context.prefix_scope, PrefixScope::Private);
    assert_eq!(expr.context.required_from_entry_id.as_deref(), Some("t1"));
    assert!(
        expr.context.fixed.iter().all(|m| {
            !m.parts
                .iter()
                .any(|p| p["text"].as_str().unwrap_or("").contains("scene"))
        }),
        "argon_expression prewarm must preserve scene = false isolation"
    );
    for target in &enabled_targets {
        assert_eq!(
            target.context.kind,
            nekos_inference::ContextKind::Snapshot {
                isolation: SnapshotIsolation::Strict
            }
        );
    }
}
