use super::{review_candidate_input, review_shared_input, verification_input};
use crate::components::context::StoryContext;
use crate::components::context::TranscriptTurn;
use crate::components::writing::TurnDraft;
use crate::components::{
    context::{context_cache_prefix, recent_transcript_input, render_transcript_prefix},
    review::{
        client::AuditTask,
        types::{AuditResult, AuditResultData},
    },
    writing::inputs::render_writer_turn_input,
};
use nekos_contracts::persistence::ArchivedTurn;
use nekos_contracts::persistence::Session;

fn context() -> StoryContext {
    StoryContext {
        session: Session {
            id: "session".into(),
            player_character: "嘉祥".into(),
            scene_id: None,
            fork_origin: None,
            last_turn_id: Some("turn-1".into()),
            context_revision: 0,
        },
        current_time: "2026-09-03T12:01:00+09:00".into(),
        scene_context: "店内很安静。".into(),
        transcript: vec![TranscriptTurn {
            turn: ArchivedTurn {
                id: "turn-1".into(),
                session_id: "session".into(),
                parent_turn_id: None,
                request_id: "request-1".into(),
                turn_sequence: 1,
                user_input: "嘉祥：我回来了。".into(),
                end_time: "2026-09-03T12:01:00+09:00".into(),
            },
            narrative: "巧克力：主人，欢迎回来！".into(),
        }],
    }
}

#[test]
fn cache_breakpoint_splits_committed_transcript() {
    let context = context();
    let base = context_cache_prefix(&context);
    let anchored = render_transcript_prefix(&context, 1);
    let prefix = format!(
        "{}{}",
        context_cache_prefix(&context),
        render_transcript_prefix(&context, 1)
    );
    let draft_config = crate::components::test_config::draft();
    let tail = render_writer_turn_input(
        &context,
        "嘉祥：午饭吃什么？",
        draft_config.draft_task().unwrap(),
    );
    assert!(base.contains("店内很安静。"));
    assert!(!base.contains("嘉祥：我回来了。"));
    assert!(anchored.contains("嘉祥：我回来了。"));
    assert_eq!(prefix, format!("{base}{anchored}"));
    assert!(prefix.contains("嘉祥：我回来了。"));
    assert!(!tail.contains("嘉祥：我回来了。"));
    assert!(tail.contains("DRAFT_TASK"));
    assert!(!tail.contains(&draft_config.instructions));
}

#[test]
fn verification_compares_original_previous_and_revised_drafts() {
    let original = TurnDraft::new(
        1,
        "时雨：时雨和哥哥的\"单人合照\"也像画一样呢！\n香草微微偏头。".into(),
    )
    .check("嘉祥")
    .unwrap();
    let previous = TurnDraft::new(
        2,
        "时雨去玄关拿回手机。\n时雨：时雨和哥哥的单人合照也像画一样呢！".into(),
    )
    .check("嘉祥")
    .unwrap();
    let revised = TurnDraft::new(
        2,
        "时雨去玄关拿回手机。\n时雨：大家都拍得特别可爱呢！".into(),
    )
    .check("嘉祥")
    .unwrap();

    let input = verification_input("只修复手机位置。", &original, &previous, &revised);

    assert!(input.contains("## 最初 Writer 候选"));
    assert!(input.contains(&format!("<original_draft>\n{}\n</original_draft>", original.narrative)));
    assert!(input.contains("## 本轮返修前稿"));
    assert!(input.contains(&format!("<previous_draft>\n{}\n</previous_draft>", previous.narrative)));
    assert!(input.contains("## 修订稿"));
    assert!(input.contains(&format!("<draft>\n{}\n</draft>", revised.narrative)));
    assert!(!input.contains("\"narrative\":"));
    assert!(!input.contains("\\n"));
    assert!(!input.contains("\\\""));
    assert!(!input.contains("elapsed_minutes"));
    assert!(!input.contains("终验任务"));

    let round1 = verification_input("只修复手机位置。", &original, &original, &revised);
    assert!(round1.contains("## 最初 Writer 候选"));
    assert!(!round1.contains("## 本轮返修前稿"));
    assert!(!round1.contains("<previous_draft>"));
    assert!(round1.contains("## 修订稿"));
    assert!(round1.contains(&format!("<original_draft>\n{}\n</original_draft>", original.narrative)));
    assert!(round1.contains(&format!("<draft>\n{}\n</draft>", revised.narrative)));
    assert!(!round1.contains("\"narrative\":"));
    assert!(!round1.contains("\\n"));
}

#[test]
fn repair_contract_is_present_once_in_initial_and_followup_requests() {
    let prompts = crate::components::test_config::review_prompts();
    let revision_config = crate::components::test_config::revision();
    let revision_prompts = revision_config.revision_prompts().unwrap();
    let context = context();
    let draft = TurnDraft::new(1, "时雨：合照很好看！".into())
        .check("嘉祥")
        .unwrap();
    let audit = AuditResult::new(AuditResultData {
        proposal_rejections: Vec::new(),

        requires_revision: true,
        review: "补足拿回手机的动作，保留合照笑点。".into(),
        elapsed_minutes: None,
    })
    .check(AuditTask::General)
    .unwrap();
    let original = crate::components::review::requirements::RepairRequirements::new(
        vec![
            crate::components::review::requirements::Finding::from_audit(
                "interaction_continuity",
                crate::components::review::protocol::ReviewResult::new(audit.clone())
                    .check(&crate::components::planning::proposals::ProposalCatalog::new(
                        vec![],
                    ))
                    .unwrap(),
            ),
        ],
        vec![],
        &[],
    )
    .unwrap()
    .repair(&prompts);
    let followup =
        super::verification_repair_instructions(&original, "手机仍在玄关。", &prompts);
    for instructions in [&original, &followup] {
        let request = crate::components::writing::inputs::writer_revision_input(
            &context,
            "嘉祥：看看照片。",
            &draft,
            instructions,
            revision_prompts,
        );
        assert_eq!(request.matches(&revision_prompts.section_intro).count(), 1);
        assert_eq!(request.matches(&revision_prompts.rules).count(), 1);
        assert!(request.contains(&audit.review));
        assert!(request.contains(&draft.narrative));
    }
    assert!(followup.contains("手机仍在玄关。"));
    assert!(followup.contains(&prompts.verification_followup_intro));
}

#[test]
fn review_sees_full_context_and_candidate() {
    let context = context();
    let prefix = format!(
        "{}{}",
        context_cache_prefix(&context),
        render_transcript_prefix(&context, 1)
    );
    let input = review_shared_input(
        &context,
        1,
        "嘉祥：午饭吃什么？",
        &TurnDraft::new(1, "巧克力：蛋糕！".into())
            .check("嘉祥")
            .unwrap(),
        "\n\n## 世界状态\n{}",
    );
    assert!(prefix.contains("嘉祥：我回来了。"));
    assert!(!input.contains("嘉祥：我回来了。"));
    assert!(!input.contains("## 缓存锚点后的对话记录"));
    assert!(input.contains("巧克力：蛋糕！"));
    assert!(input.find("## 世界状态").unwrap() < input.find("## 当前时间").unwrap());
    assert!(input.find("## 当前时间").unwrap() < input.find("## Writer 候选").unwrap());

    let with_tail = review_shared_input(
        &context,
        0,
        "嘉祥：午饭吃什么？",
        &TurnDraft::new(1, "巧克力：蛋糕！".into())
            .check("嘉祥")
            .unwrap(),
        "\n\n## 世界状态\n{}",
    );
    assert!(with_tail.starts_with("## 缓存锚点后的对话记录\n"));
    assert!(with_tail.contains("嘉祥：我回来了。"));
}

#[test]
fn recent_review_context_uses_only_requested_turns() {
    let mut context = context();
    let mut older = context.transcript[0].clone();
    older.turn.id = "turn-0".into();
    older.turn.user_input = "嘉祥：更早的记录。".into();
    context.transcript.insert(0, older);

    let recent = recent_transcript_input(&context, 1);
    let candidate = review_candidate_input(
        &context,
        "嘉祥：午饭吃什么？",
        &TurnDraft::new(1, "巧克力：\"蛋糕\"！\n香草端出茶杯。".into())
            .check("嘉祥")
            .unwrap(),
    );

    assert!(!recent.contains("更早的记录"));
    assert!(recent.contains("嘉祥：我回来了。"));
    assert!(!recent.contains("巧克力：\"蛋糕\"！"));
    assert!(candidate.contains("<draft>\n巧克力：\"蛋糕\"！\n香草端出茶杯。\n</draft>"));
    assert!(!candidate.contains("\"narrative\":"));
    assert!(!candidate.contains("\\n"));
    assert!(!candidate.contains("\\\""));
}
