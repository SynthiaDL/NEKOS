use std::fmt::Write as _;

use crate::runtime_types::{AuditResult, ContextDraft, TranscriptTurn, TurnDraft};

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
    let mut output = context_cache_prefix(context);
    output.push_str(&anchored_transcript_input(context, through));
    output
}

pub fn writer_tail(
    context: &ContextDraft,
    after: usize,
    user_input: &str,
    options_enabled: bool,
) -> String {
    let mut output = String::new();
    output.push_str("## 缓存锚点后的对话记录\n");
    append_transcript(&mut output, &context.transcript[after..]);
    let _ = write!(
        output,
        "\n## 当前时间\n\n{}\n\n## 本轮用户输入\n\n{}\n\n## 任务\n\n继续场景，返回经过分钟数与正文。",
        context.current_time, user_input
    );
    if options_enabled {
        output.push_str("另可提供自然、具体的后续用户输入候选及其短标签。");
    } else {
        output.push_str("不要生成候选选项。");
    }
    output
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
    let draft = serde_json::to_string_pretty(draft).expect("turn draft is serializable");
    let _ = write!(
        output,
        "\n\n## 返修模式\n\n下面是待修订稿和必须执行的修复说明。保留既定事实、人物动机、必要结果与无关剧情方向；为彻底消除指出的问题，可以删除、合并或重写与问题模式相连的完整句段，不必逐句保留未被单独点名却延续同一问题的表达。返回完整修订结果。\n\n### 待修订稿\n\n<draft>\n{draft}\n</draft>\n\n### 修复说明\n\n{instructions}"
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
    let draft = serde_json::to_string_pretty(draft).expect("turn draft is serializable");
    let _ = write!(
        output,
        "\n\n## 当前时间\n\n{}\n\n## 本轮用户输入\n\n{}\n\n## Writer 候选\n\n<draft>\n{draft}\n</draft>",
        context.current_time, user_input
    );
    output
}

pub fn audit_input(question: &str) -> String {
    format!("## 本次唯一审查问题\n\n{question}")
}

pub fn repair_instructions(audits: &[(&str, &AuditResult)]) -> String {
    let mut output = String::from(
        "请修复以下专项审校明确指出的问题。保留既定事实、人物动机和必要结果；为彻底消除同一问题模式，可以删除、合并或重写与其相连的完整句段。不要改变无关事实与剧情方向。\n",
    );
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
        "上一版修订未通过终验。以当前待修订稿为准，只处理最新终验指出的残留，并保持已经解决的原始要求不回退。可以删除、合并或重写与残留模式相连的完整句段；保留既定事实、人物动机、必要结果与无关剧情方向。\n\n## 原始修复要求\n\n{original}\n\n## 最新终验残留\n\n{}",
        review.trim()
    )
}

pub fn verification_input(
    instruction: &str,
    repair_instructions: &str,
    revised: &TurnDraft,
) -> String {
    let revised = serde_json::to_string_pretty(revised).expect("turn draft is serializable");
    format!(
        "## 终验任务\n\n{instruction}\n\n## 原修复说明\n\n{repair_instructions}\n\n## 修订稿\n\n<draft>\n{revised}\n</draft>"
    )
}

pub fn transcript_tail_text(entries: &[TranscriptTurn]) -> String {
    let mut output = String::new();
    append_transcript(&mut output, entries);
    output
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

#[cfg(test)]
mod tests {
    use super::{
        anchored_transcript_input, context_cache_prefix, corrector_candidate_input,
        corrector_shared_input, recent_transcript_input, repair_instructions, writer_cache_prefix,
        writer_tail,
    };
    use crate::runtime_types::{
        ArchivedTurn, AuditResult, ContextDraft, Session, TranscriptTurn, TurnDraft,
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
        assert!(tail.contains("不要生成候选选项"));
    }

    #[test]
    fn repair_instructions_preserve_only_failing_audits_in_order() {
        let pass = AuditResult {
            requires_revision: false,
            review: "通过。".into(),
        };
        let first = AuditResult {
            requires_revision: true,
            review: "修复连续性。".into(),
        };
        let second = AuditResult {
            requires_revision: true,
            review: "降低触发频率。".into(),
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
