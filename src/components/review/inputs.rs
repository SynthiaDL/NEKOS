//! Prompt rendering for narrative generation, auditing and proposal feedback.
use crate::{
    Result,
    domain::proposal_feedback::{Proposal, RejectionRecord, feedback_input, sanitize_metadata},
};
use serde_json::{Value, json};
use std::fmt::Write as _;

use crate::{
    components::review::types::AuditResult,
    domain::{
        narrative::TurnDraft,
        turns::{ContextDraft, TranscriptTurn},
    },
};

pub fn context_cache_prefix(context: &ContextDraft) -> String {
    let mut output = String::new();
    output.push_str("## 主控人物\n\n");
    output.push_str(&context.session.player_character);
    output.push_str("\n\n## Session 追加设定（可选）\n\n");
    output.push_str(or_none(&context.character_canon));
    output.push_str("\n\n## 场景前情\n\n");
    output.push_str(or_none(&context.scene_context));
    output
}

pub fn writer_context_cache_prefix(context: &ContextDraft) -> String {
    context_cache_prefix(context)
}

pub fn anchored_transcript_input(context: &ContextDraft, through: usize) -> String {
    let mut output = String::new();
    output.push_str("\n\n## 已提交对话记录\n");
    append_transcript(&mut output, &context.transcript[..through]);
    output
}

pub fn recent_transcript_input(context: &ContextDraft, turns: usize) -> String {
    let start = context.transcript.len().saturating_sub(turns);
    let mut output = String::from("\n\n## 最近已提交对话记录\n");
    append_transcript(&mut output, &context.transcript[start..]);
    output
}

pub fn writer_cache_prefix(context: &ContextDraft, through: usize) -> String {
    let mut output = writer_context_cache_prefix(context);
    output.push_str(&anchored_transcript_input(context, through));
    output
}

pub fn writer_tail(
    context: &ContextDraft,
    _after: usize,
    user_input: &str,
    _options_enabled: bool,
) -> String {
    format!(
        "## 当前时间\n\n{}\n\n## 本轮用户输入\n\n{}\n\n## 任务\n\n依系统指令生成下一互动拍。",
        context.current_time, user_input
    )
}

pub fn writer_revision_input(
    context: &ContextDraft,
    after: usize,
    user_input: &str,
    draft: &TurnDraft,
    instructions: &str,
    options_enabled: bool,
) -> String {
    let mut output = writer_tail(context, after, user_input, options_enabled);
    let draft = serialize_writer_draft(draft);
    let _ = write!(
        output,
        "\n\n## 返修模式\n\n下面是待修订稿和必须执行的修复说明。执行范围受控的返修：解决修复说明指出的问题，并允许为自然整合修复而改写相邻句段、调整句序或段落结构。不得无关地新增、删除或实质改变原稿中的事实与动作、人物意图和判断、态度与情绪强度、关系指向、笑点、个性化表现及必要结果；但不要求逐句或逐字复原，语义与人物功能等价的换词、概括、重组和衔接调整不算改坏。为彻底消除被指出的同一问题模式，可以删除、合并或重写直接相关的完整句段。返回连贯自然的完整修订结果。\n\n### 待修订稿\n\n<draft>\n{draft}\n</draft>\n\n### 修复说明\n\n{instructions}"
    );
    output
}

pub fn corrector_context_input(context: &ContextDraft, after: usize, user_input: &str) -> String {
    let mut output = String::from("## 缓存锚点后的对话记录\n");
    append_transcript(&mut output, &context.transcript[after..]);
    let _ = write!(
        output,
        "\n\n## 当前时间\n\n{}\n\n## 本轮用户输入\n\n{}",
        context.current_time, user_input
    );
    output
}

pub fn corrector_shared_input(
    context: &ContextDraft,
    after: usize,
    user_input: &str,
    draft: &TurnDraft,
) -> String {
    let mut output = String::from("## 缓存锚点后的对话记录\n");
    append_transcript(&mut output, &context.transcript[after..]);
    output.push_str(&corrector_candidate_input(context, user_input, draft));
    output
}

pub fn corrector_candidate_input(
    context: &ContextDraft,
    user_input: &str,
    draft: &TurnDraft,
) -> String {
    let mut output = String::new();
    let draft = serialize_writer_draft(draft);
    let _ = write!(
        output,
        "\n\n## 当前时间\n\n{}\n\n## 本轮用户输入\n\n{}\n\n## Writer 候选\n\n<draft>\n{draft}\n</draft>",
        context.current_time, user_input
    );
    output
}

pub fn audit_input() -> &'static str {
    ""
}

pub fn repair_instructions(audits: &[(&str, &AuditResult)]) -> String {
    let mut output = String::from("请落实以下专项审校指出的修复目标。\n");
    for (name, audit) in audits {
        if !audit.requires_revision {
            continue;
        }
        let _ = write!(output, "\n## [{name}]\n\n{}\n", audit.review.trim());
    }
    output
}

pub fn verification_repair_instructions(original: &str, review: &str) -> String {
    format!(
        "上一版修订未通过终验。以当前待修订稿为准，处理最新终验指出的实质残留，并保持已经解决的原始要求不回退。\n\n## 原始修复要求\n\n{original}\n\n## 最新终验残留\n\n{}",
        review.trim()
    )
}

pub fn verification_input(
    repair_instructions: &str,
    original: &TurnDraft,
    previous: &TurnDraft,
    revised: &TurnDraft,
) -> String {
    let original = serialize_writer_draft(original);
    let previous = serialize_writer_draft(previous);
    let revised = serialize_writer_draft(revised);
    format!(
        "## 原修复说明\n\n{repair_instructions}\n\n## 最初 Writer 候选\n\n<original_draft>\n{original}\n</original_draft>\n\n## 本轮返修前稿\n\n<previous_draft>\n{previous}\n</previous_draft>\n\n## 修订稿\n\n<draft>\n{revised}\n</draft>"
    )
}

fn serialize_writer_draft(draft: &TurnDraft) -> String {
    serde_json::to_string_pretty(&serde_json::json!({
        "narrative": draft.narrative,
        "options": draft.options,
    }))
    .expect("turn draft is serializable")
}

fn append_transcript(output: &mut String, entries: &[TranscriptTurn]) {
    if entries.is_empty() {
        output.push_str("\n（无）\n");
        return;
    }
    for entry in entries {
        let _ = write!(
            output,
            "\n### 时间：{}\n\n用户：\n{}\n\n场景：\n{}\n",
            entry.turn.end_time, entry.turn.user_input, entry.narrative
        );
    }
}

fn or_none(value: &str) -> &str {
    if value.trim().is_empty() {
        "（无）"
    } else {
        value
    }
}

pub const INSTRUCTIONS: &str = "\n提案否决反馈：proposal_catalog 提供本轮可引用的 opening/setup/payoff；它们不是既定事实。仅在当前专项职责内，发现错误源于提案本身时填写 proposal_rejections，否则返回空数组。每条须引用 reference，说明 faulty_premise 和 basis；不得把 Writer 自行添加的错误、未使用提案、软性风格建议或戏剧效果欠佳归罪于提案。current_proposal 只拒绝本次演出；future_plan 仅在错误前提会持续破坏关联计划时使用，future_impact 必须解释持续影响。错误 payoff 不自动废弃有效伏笔。保留既定事实及相容内容，不要求回滚已提交历史。任何新否决都必须返回需要返修（requires_revision=true 或 passed=false）；终验仅可就原修复范围内尚未消除的问题或返修新引入的实质错误追加否决，不重新扩大审查范围。已列入 proposal_rejections 的错误前提不得再次作为事实或执行依据。";

/// Render from structured planning data after applying feedback, never by parsing prompt text.
pub fn render_inputs(
    inputs: Option<&crate::components::planning::output::WorldInputs>,
    snapshot: Option<&crate::domain::world::WorldState>,
    proposals: &[Proposal],
    records: &[RejectionRecord],
    turn: usize,
) -> Result<(String, String)> {
    let mut state = json!(snapshot);
    sanitize_metadata(&mut state);
    if let Some(hooks) = state
        .pointer_mut("/drama/creative/hooks")
        .and_then(Value::as_array_mut)
    {
        for hook in hooks {
            if snapshot.and_then(|s| s.drama.as_ref()).is_some_and(|s| {
                s.creative
                    .hook_plan_blocked(hook["id"].as_str().unwrap_or_default())
            }) {
                hook["proposal"]["future_direction"] = Value::Null;
                hook["proposal"]["required_conditions"] = json!([]);
                hook["proposal"]["invalidating_conditions"] = json!([]);
            }
        }
    }
    let (writer, authority) = match inputs {
        Some(inputs) => (
            inputs.writer_input(snapshot, turn)?,
            inputs.authority_input(&state)?,
        ),
        None => (String::new(), String::new()),
    };
    let mut active_catalog = json!(proposals);
    for proposal in active_catalog.as_array_mut().unwrap() {
        if records
            .iter()
            .any(|r| r.rejection.proposal_ref == proposal["reference"].as_str().unwrap_or_default())
        {
            proposal.as_object_mut().unwrap().remove("content");
            proposal["rejected"] = true.into();
        }
    }
    let metadata = format!(
        "\n\n## 创作提案审查引用与否决反馈\n{}\n被否决的是创作指令及错误前提，不撤销已发生事实。不得为兑现提案恢复错误前提；允许保留相容内容。",
        json!({"proposal_catalog":active_catalog,"proposal_rejections":feedback_input(records)})
    );
    Ok((writer + &metadata, authority + &metadata))
}

#[cfg(test)]
mod tests {
    use super::{
        anchored_transcript_input, context_cache_prefix, corrector_candidate_input,
        corrector_shared_input, recent_transcript_input, repair_instructions, verification_input,
        writer_cache_prefix, writer_tail,
    };
    use crate::{
        components::review::types::AuditResult,
        contracts::persistence::{ArchivedTurn, Session},
        domain::{
            narrative::TurnDraft,
            turns::{ContextDraft, TranscriptTurn},
        },
    };

    fn context() -> ContextDraft {
        ContextDraft {
            session: Session {
                id: "session".into(),
                player_character: "嘉祥".into(),
                scene_id: None,
                parent_session_id: None,
                parent_session_last_turn_id: None,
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
            character_canon: "人物设定".into(),
        }
    }

    #[test]
    fn cache_breakpoint_splits_committed_transcript() {
        let context = context();
        let base = context_cache_prefix(&context);
        let anchored = anchored_transcript_input(&context, 1);
        let prefix = writer_cache_prefix(&context, 1);
        let tail = writer_tail(&context, 1, "嘉祥：午饭吃什么？", false);
        assert!(base.contains("店内很安静。"));
        assert!(!base.contains("嘉祥：我回来了。"));
        assert!(anchored.contains("嘉祥：我回来了。"));
        assert_eq!(prefix, format!("{base}{anchored}"));
        assert!(prefix.contains("嘉祥：我回来了。"));
        assert!(!tail.contains("嘉祥：我回来了。"));
        assert!(tail.contains("依系统指令生成下一互动拍"));
        assert!(!tail.contains("不要重置互动焦点"));
    }

    #[test]
    fn repair_instructions_preserve_only_failing_audits_in_order() {
        let pass = AuditResult {
            proposal_rejections: Vec::new(),
            voice_style: None,

            requires_revision: false,
            review: "通过。".into(),
            elapsed_minutes: None,
        };
        let first = AuditResult {
            proposal_rejections: Vec::new(),
            voice_style: None,

            requires_revision: true,
            review: "修复连续性。".into(),
            elapsed_minutes: Some(8),
        };
        let second = AuditResult {
            proposal_rejections: Vec::new(),
            voice_style: None,

            requires_revision: true,
            review: "降低触发频率。".into(),
            elapsed_minutes: None,
        };
        let repair = repair_instructions(&[
            ("continuity", &first),
            ("character", &pass),
            ("frequency", &second),
        ]);

        assert!(repair.contains("## [continuity]"));
        assert!(repair.contains("修复连续性。"));
        assert!(!repair.contains("## [character]"));
        assert!(!repair.contains("通过。"));
        assert!(repair.contains("## [frequency]"));
        assert!(repair.find("continuity").unwrap() < repair.find("frequency").unwrap());
    }

    #[test]
    fn verification_compares_original_previous_and_revised_drafts() {
        let original = TurnDraft {
            elapsed_minutes: 1,
            narrative: "时雨：时雨和哥哥的单人合照也像画一样呢！".into(),
            options: Vec::new(),
        };
        let previous = TurnDraft {
            elapsed_minutes: 2,
            narrative: "时雨去玄关拿回手机。时雨：时雨和哥哥的单人合照也像画一样呢！".into(),
            options: Vec::new(),
        };
        let revised = TurnDraft {
            elapsed_minutes: 2,
            narrative: "时雨去玄关拿回手机。时雨：大家都拍得特别可爱呢！".into(),
            options: Vec::new(),
        };

        let input = verification_input("只修复手机位置。", &original, &previous, &revised);

        assert!(input.contains("## 最初 Writer 候选"));
        assert!(input.contains("时雨和哥哥的单人合照也像画一样呢"));
        assert!(input.contains("## 本轮返修前稿"));
        assert!(input.contains("## 修订稿"));
        assert!(!input.contains("elapsed_minutes"));
        assert!(!input.contains("终验任务"));
        assert!(input.contains("大家都拍得特别可爱呢"));
    }

    #[test]
    fn repair_contract_is_present_once_in_initial_and_followup_requests() {
        let context = context();
        let draft = TurnDraft {
            elapsed_minutes: 1,
            narrative: "时雨：合照很好看！".into(),
            options: Vec::new(),
        };
        let audit = AuditResult {
            proposal_rejections: Vec::new(),
            voice_style: None,

            requires_revision: true,
            review: "补足拿回手机的动作，保留合照笑点。".into(),
            elapsed_minutes: None,
        };
        let original = repair_instructions(&[("continuity_reality", &audit)]);
        let followup = super::verification_repair_instructions(&original, "手机仍在玄关。");
        for instructions in [&original, &followup] {
            let request = super::writer_revision_input(
                &context,
                1,
                "嘉祥：看看照片。",
                &draft,
                instructions,
                false,
            );
            assert_eq!(request.matches("执行范围受控的返修").count(), 1);
            assert_eq!(request.matches("态度与情绪强度、关系指向、笑点").count(), 1);
            assert!(request.contains(&audit.review));
            assert!(request.contains(&draft.narrative));
        }
        assert!(followup.contains("手机仍在玄关。"));
        assert!(followup.contains("保持已经解决的原始要求不回退"));
    }

    #[test]
    fn corrector_sees_full_context_and_candidate() {
        let context = context();
        let prefix = writer_cache_prefix(&context, 1);
        let input = corrector_shared_input(
            &context,
            1,
            "嘉祥：午饭吃什么？",
            &TurnDraft {
                elapsed_minutes: 1,
                narrative: "巧克力：蛋糕！".into(),
                options: Vec::new(),
            },
        );
        assert!(prefix.contains("嘉祥：我回来了。"));
        assert!(!input.contains("嘉祥：我回来了。"));
        assert!(input.contains("巧克力：蛋糕！"));
    }

    #[test]
    fn recent_corrector_context_uses_only_requested_turns() {
        let mut context = context();
        let mut older = context.transcript[0].clone();
        older.turn.id = "turn-0".into();
        older.turn.user_input = "嘉祥：更早的记录。".into();
        context.transcript.insert(0, older);

        let recent = recent_transcript_input(&context, 1);
        let candidate = corrector_candidate_input(
            &context,
            "嘉祥：午饭吃什么？",
            &TurnDraft {
                elapsed_minutes: 1,
                narrative: "巧克力：蛋糕！".into(),
                options: Vec::new(),
            },
        );

        assert!(!recent.contains("更早的记录"));
        assert!(recent.contains("嘉祥：我回来了。"));
        assert!(!recent.contains("巧克力：蛋糕！"));
        assert!(candidate.contains("巧克力：蛋糕！"));
    }
}
