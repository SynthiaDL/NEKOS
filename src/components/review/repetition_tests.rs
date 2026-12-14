use super::*;
use crate::components::context::TranscriptTurn;
use nekos_contracts::persistence::{ArchivedTurn, Session};
fn config() -> RepetitionConfig {
    RepetitionConfig {
        enabled: true,
        actors: vec!["npc".into()],
        history: HistoryPolicy::compact(55_000, 16).unwrap(),
        instructions: "for {{PLAYER_CHARACTER}}".into(),
        finding_intro: "REPETITION_FINDING".into(),
        revision_guidance: "## 重复修正的局部授权\n局部授权说明".into(),
        recent_window: 8,
        focus_window: 4,
        replay_window: 16,
    }
}
fn checked_config(repetition: RepetitionConfig) -> super::super::config::CheckedReviewConfig {
    let mut raw = crate::components::test_config::review();
    raw.repetition = repetition;
    raw.check().unwrap()
}
fn context() -> StoryContext {
    StoryContext {
        session: Session {
            id: "session".into(),
            player_character: "player".into(),
            scene_id: None,
            fork_origin: None,
            last_turn_id: Some("t20".into()),
            context_revision: 0,
        },
        current_time: "2026-11-05T00:00:00Z".into(),
        scene_context: "scene".into(),
        transcript: (1..=20)
            .map(|n| TranscriptTurn {
                turn: ArchivedTurn {
                    id: format!("t{n}"),
                    session_id: "session".into(),
                    parent_turn_id: None,
                    request_id: format!("r{n}"),
                    turn_sequence: n,
                    user_input: format!("input-{n}"),
                    end_time: "2026-11-05T00:00:00Z".into(),
                },
                narrative: format!("narrative-{n}"),
            })
            .collect(),
    }
}
fn request(context: &StoryContext) -> RepetitionRequest {
    let checked = checked_config(config());
    prepare(
        checked.repetition(),
        &RepetitionInput {
            context,
            user_input: "current input",
            draft: &crate::components::writing::TurnDraft::new(
                99,
                "npc repeats the extra comment".into(),
            )
            .check("player")
            .unwrap(),
            planner_context: None,
            attempt_id: "attempt",
            request_id: "request",
        },
    )
    .unwrap()
}
fn result() -> RepetitionResult {
    RepetitionResult {
        feedback: vec![Feedback {
            fragment: "extra comment".into(),
            instruction: "concentrated writer-added commentary; omit the extra comment".into(),
            actors: vec!["npc".into()],
            evidence: vec![Evidence {
                dimension: Dimension::Recent,
                turns: vec![19, 20],
            }],
            planner_refs: vec![],
            preserve: vec![
                "valid direction, player request and first choice consequence".into(),
            ],
            editable_scope: EditableScope::RewriteRealization,
        }],
    }
}
fn parse_metadata(raw: &str) -> Option<serde_json::Value> {
    let rest = raw.strip_prefix("## metadata\n")?;
    let line = rest.lines().next().unwrap();
    Some(serde_json::from_str(line).unwrap())
}
#[test]
fn request_exposes_independent_windows_with_explicit_committed_identity() {
    let mut story = context();
    story.transcript[4].turn.user_input = "line 1\n\"quoted\" input-5".into();
    story.transcript[4].narrative = "npc: \"quoted\"\nline 2".into();
    let checked = checked_config(config());
    let request = prepare(
        checked.repetition(),
        &RepetitionInput {
            context: &story,
            user_input: "current \"input\"\nnext line",
            draft: &crate::components::writing::TurnDraft::new(
                99,
                "npc: \"repeats\"\nthe extra comment".into(),
            )
            .check("player")
            .unwrap(),
            planner_context: None,
            attempt_id: "attempt",
            request_id: "request",
        },
    )
    .unwrap();
    let raw_text = request.context.input.text();
    let metadata = parse_metadata(&raw_text).expect("metadata section");
    assert!(metadata.get("recent_history").is_none());
    assert!(metadata.get("replay_history").is_none());
    assert_eq!(metadata["recent_from_turn"], 13);
    assert_eq!(metadata["replay_from_turn"], 5);
    assert!(metadata.get("policy").is_none());
    assert!(metadata.get("actors").is_none());
    assert!(metadata.get("planner_context").is_none());
    assert!(!raw_text.contains("## history"));
    assert!(!raw_text.contains("narrative-5"));
    assert!(!raw_text.contains("narrative-20"));
    let (_, current_section) = raw_text.split_once("\n\n## current\n\n").unwrap();
    assert_eq!(
        current_section,
        "### turn: 21\n\n[user_input]\ncurrent \"input\"\nnext line\n\n[narrative]\nnpc: \"repeats\"\nthe extra comment"
    );
    assert!(!raw_text.contains("\\n"));
    assert!(!raw_text.contains("\\\""));
    assert!(!raw_text.contains("\"turn_id\""));
    assert!(!raw_text.contains("\"actors\""));
    assert!(!raw_text.contains("\"scene\""));
    assert!(!raw_text.contains("elapsed_minutes"));
    assert!(!raw_text.contains("\"options\""));
    assert_eq!(
        request.context.kind,
        nekos_inference::ContextKind::Snapshot {
            isolation: SnapshotIsolation::Strict
        }
    );
    assert_eq!(request.context.prefix_scope, PrefixScope::Private);
    assert_eq!(
        request.context.compaction,
        nekos_inference::CompactionPolicy::compact(55_000, 16).unwrap()
    );
    assert_eq!(
        request.context.required_from_entry_id.as_deref(),
        Some("t5")
    );
    assert!(!request.context.fixed.is_empty());
    assert_eq!(request.context.history.len(), 20);
    assert_eq!(request.context.history[4].id, "t5");
    let turn5_text = request.context.history[4].messages[0].parts[0]["text"]
        .as_str()
        .unwrap();
    assert!(turn5_text.contains("### Turn 5 | "));
    assert!(turn5_text.contains("line 1\n\"quoted\" input-5"));
    assert!(turn5_text.contains("npc: \"quoted\"\nline 2"));
    assert!(request.instructions.starts_with("for player\n\n## 本任务固定配置"));
    assert!(request.instructions.contains("- `recent_window`: 8"));
    assert!(request.instructions.contains("- `focus_window`: 4"));
    assert!(request.instructions.contains("- `replay_window`: 16"));
    assert!(request.instructions.contains("- `actors`: [\"npc\"]"));
    assert_eq!(
        request.context.authority.unwrap().committed_turn_ids,
        (1..=20).map(|n| format!("t{n}")).collect::<Vec<_>>()
    );
}
#[test]
fn merged_evidence_keeps_independent_windows() {
    let request = request(&context());
    let mut older = result();
    older.feedback[0].evidence[0].turns = vec![5];
    assert!(request.accept(older.clone()).is_err());
    older.feedback[0].evidence[0].dimension = Dimension::Replay;
    assert!(request.accept(older.clone()).is_ok());
    // Turns earlier than replay_from_turn remain in physical history for prefix continuity
    // but must still be rejected as replay evidence.
    let mut before_replay_window = older.clone();
    before_replay_window.feedback[0].evidence[0].turns = vec![4];
    assert!(request.accept(before_replay_window).is_err());
    older.feedback[0].evidence.push(Evidence {
        dimension: Dimension::Recent,
        turns: vec![5],
    });
    assert!(request.accept(older.clone()).is_err());
    older.feedback[0].evidence[1].turns = vec![19];
    assert!(request.accept(older.clone()).is_ok());
    older.feedback[0].evidence[0].turns = vec![21];
    assert!(request.accept(older).is_err());
}
#[test]
fn final_feedback_needs_no_redundant_judgment_or_pattern() {
    let wire = serde_json::to_value(result()).unwrap();
    assert_eq!(wire.as_object().unwrap().len(), 1);
    let parsed: RepetitionResult = serde_json::from_value(wire.clone()).unwrap();
    assert!(
        request(&context())
            .accept(parsed)
            .unwrap()
            .requires_revision()
    );
    let schema = serde_json::to_value(schema_for!(RepetitionResult)).unwrap();
    assert!(schema["properties"].get("recent").is_none());
    assert!(schema["properties"].get("replay").is_none());
    let mut obsolete = wire;
    obsolete["recent"] = serde_json::json!([]);
    assert!(serde_json::from_value::<RepetitionResult>(obsolete).is_err());
}
#[test]
fn final_feedback_rejects_missing_content_unknown_actors_and_duplicates() {
    let request = request(&context());
    for field in ["fragment", "instruction", "preserve", "actors", "evidence"] {
        let mut value = serde_json::to_value(result()).unwrap();
        value["feedback"][0][field] = if matches!(field, "fragment" | "instruction") {
            serde_json::json!("")
        } else {
            serde_json::json!([])
        };
        assert!(
            request
                .accept(serde_json::from_value(value).unwrap())
                .is_err(),
            "{field}"
        );
    }
    let mut unknown = result();
    unknown.feedback[0].actors = vec!["unknown".into()];
    assert!(request.accept(unknown).is_err());
    let mut duplicate = result();
    duplicate.feedback.push(duplicate.feedback[0].clone());
    assert!(request.accept(duplicate).is_err());
    let mut duplicate = result();
    let group = duplicate.feedback[0].evidence[0].clone();
    duplicate.feedback[0].evidence.push(group);
    assert!(request.accept(duplicate).is_err());
}
#[test]
fn feedback_must_locate_current_text_not_paraphrase_or_history() {
    let request = request(&context());
    let mut unrelated = result();
    unrelated.feedback[0].fragment = "a paraphrase of the comment".into();
    assert!(request.accept(unrelated).is_err());
    let mut wider = result();
    wider.feedback[0].fragment = "npc repeats the extra comment".into();
    assert!(request.accept(wider).is_ok());
}
#[test]
fn edit_scope_cannot_erase_committed_facts_or_invent_pending_openings() {
    let request = request(&context());
    let mut committed = result();
    committed.feedback[0].editable_scope = EditableScope::ContinueCommittedEventOnly;
    assert!(request.accept(committed).is_ok());
    let mut pending = result();
    pending.feedback[0].editable_scope = EditableScope::ReviseUncommittedOpening;
    assert!(request.accept(pending.clone()).is_err());
    pending.feedback[0].planner_refs = vec!["invented-opening".into()];
    assert!(request.accept(pending).is_err());
}
#[test]
fn empty_history_allows_clear_verdict_without_fabricated_evidence() {
    let mut context = context();
    context.transcript.clear();
    context.session.last_turn_id = None;
    let request = request(&context);
    let raw_text = request.context.input.text();
    assert!(parse_metadata(&raw_text).is_none());
    assert!(raw_text.starts_with("## current\n\n### turn: 1\n\n"));
    assert_eq!(request.context.required_from_entry_id, None);
    assert!(request.context.history.is_empty());
    let mut clear = result();
    clear.feedback.clear();
    assert!(!request.accept(clear).unwrap().requires_revision());
    assert!(
        request
            .context
            .authority
            .unwrap()
            .committed_turn_ids
            .is_empty()
    );
}
#[test]
fn opening_edit_authority_uses_typed_pending_proposals_not_reference_spelling() {
    use crate::components::planning::{
        drama::events::{ComedyBeatMode, ComedyOpening},
        proposals::{Proposal, ProposalContent},
    };
    let context = context();
    let proposals = [Proposal {
        reference: "renamed-current-proposal".into(),
        content: ProposalContent::Opening {
            direction_id: "d".into(),
            opening: ComedyOpening {
                mode: ComedyBeatMode::Closing,
                buildup: "extra comment".into(),
                punch: "line".into(),
                aftershock: Some("after".into()),
                actors: vec!["npc".into()],
                selection_actors: vec!["npc".into()],
                unresolved: None,
                gag_premise: None,
            },
        },
    }];
    let checked = checked_config(config());
    let request = prepare(
        checked.repetition(),
        &RepetitionInput {
            context: &context,
            user_input: "current input",
            draft: &crate::components::writing::TurnDraft::new(
                99,
                "npc repeats the extra comment".into(),
            )
            .check("player")
            .unwrap(),
            planner_context: Some(RepetitionView {
                writing: None,
                proposals: proposals.iter().map(Proposal::reference_view).collect(),
                active_running_gag: None,
            }),
            attempt_id: "attempt",
            request_id: "request",
        },
    )
    .unwrap();
    let mut pending = result();
    pending.feedback[0].editable_scope = EditableScope::ReviseUncommittedOpening;
    pending.feedback[0].planner_refs = vec!["opening:misleading-label".into()];
    assert!(request.accept(pending.clone()).is_err());
    pending.feedback[0].planner_refs = vec!["renamed-current-proposal".into()];
    assert!(request.accept(pending).is_ok());
    assert_eq!(proposals[0].reference, "renamed-current-proposal");
    let raw_text = request.context.input.text();
    let metadata = parse_metadata(&raw_text).expect("metadata with planner_context");
    assert!(metadata.get("planner_context").is_some());
    assert_eq!(metadata["recent_from_turn"], 13);
    assert_eq!(metadata["replay_from_turn"], 5);

    let mut empty_story = context;
    empty_story.transcript.clear();
    empty_story.session.last_turn_id = None;
    let empty_with_planner = prepare(
        checked.repetition(),
        &RepetitionInput {
            context: &empty_story,
            user_input: "current input",
            draft: &crate::components::writing::TurnDraft::new(
                99,
                "npc repeats the extra comment".into(),
            )
            .check("player")
            .unwrap(),
            planner_context: Some(RepetitionView {
                writing: None,
                proposals: proposals.iter().map(Proposal::reference_view).collect(),
                active_running_gag: None,
            }),
            attempt_id: "attempt",
            request_id: "request",
        },
    )
    .unwrap();
    let empty_raw = empty_with_planner.context.input.text();
    let empty_meta = parse_metadata(&empty_raw).expect("metadata when planner_context is set");
    assert!(empty_meta.get("planner_context").is_some());
    assert!(empty_meta.get("recent_from_turn").is_none());
    assert!(empty_meta.get("replay_from_turn").is_none());
    assert!(empty_raw.contains("\n\n## current\n\n"));
    assert!(!empty_raw.contains("## history"));
    assert_eq!(empty_with_planner.context.required_from_entry_id, None);
}
#[test]
fn feedback_authorizes_adjustment_without_enforcing_aesthetic_goal_in_verification() {
    let cfg = config();
    let prompts = crate::components::test_config::review_prompts();
    let assessment = request(&context()).accept(result()).unwrap();
    let finding = assessment.finding(&cfg.finding_intro, "## 重复修正的局部授权\n局部授权细则");
    assert_eq!(
        finding.scope,
        super::super::requirements::RequirementScope::AuthorizedAdjustment
    );
    let requirements =
        super::super::requirements::RepairRequirements::new(vec![finding], vec![], &[])
            .unwrap();
    let verification = requirements.verification(&prompts);
    let (required, authorized) = verification.split_once("## 已授权的软调整").unwrap();
    assert!(!required.contains("extra comment"));
    assert!(authorized.contains("extra comment"));
    assert!(authorized.contains(&prompts.soft_adjustments_intro));
    assert!(!verification.contains("## 重复修正的局部授权"));
    let repair = requirements.repair(&prompts);
    assert!(repair.contains(&cfg.finding_intro));
    assert!(repair.contains("## 重复修正的局部授权"));
    assert!(repair.contains("局部授权细则"));

    let clear = request(&context())
        .accept(RepetitionResult { feedback: vec![] })
        .unwrap();
    assert!(
        clear
            .finding(&cfg.finding_intro, "## 重复修正的局部授权")
            .repair_guidance
            .is_none()
    );
}
#[test]
fn runtime_player_character_is_excluded_from_repetition_actors() {
    let mut cfg = config();
    cfg.actors = vec!["npc".into(), "player".into()];
    let checked = checked_config(cfg);

    let context = context();
    let request = prepare(
        checked.repetition(),
        &RepetitionInput {
            context: &context,
            user_input: "current input",
            draft: &crate::components::writing::TurnDraft::new(
                99,
                "player and npc repeat the extra comment".into(),
            )
            .check("player")
            .unwrap(),
            planner_context: None,
            attempt_id: "attempt",
            request_id: "request",
        },
    )
    .unwrap();
    let raw_text = request.context.input.text();
    let metadata = parse_metadata(&raw_text).expect("metadata section");
    assert!(metadata.get("actors").is_none());
    assert!(!raw_text.contains("\"actors\""));
    assert!(request.instructions.contains("- `actors`: [\"npc\"]"));
    assert!(!request.instructions.contains("\"player\""));

    let mut targeting_player = result();
    targeting_player.feedback[0].actors = vec!["player".into()];
    assert!(request.accept(targeting_player).is_err());
}
