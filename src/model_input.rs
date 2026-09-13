use std::fmt::Write as _;

use crate::runtime_types::{
    AuditResult, ContextDraft, DirectorDecision, DirectorVisibility, TranscriptTurn, TurnDraft,
};

pub fn context_cache_prefix(context: &ContextDraft) -> String {
    let mut output = String::new();
    output.push_str("## 主控人物\n\n");
    output.push_str(&context.session.player_character);
    output.push_str("\n\n## Session 追加设定（可选）\n\n");
    output.push_str(or_none(&context.character_canon));
    output.push_str("\n\n## 场景前情\n\n");
    output.push_str(or_none(&context.scene_context));
    output.push_str("\n\n## 已提交 Director 世界状态\n\n");
    if context.director_facts.is_empty() {
        output.push_str("（无）");
    } else {
        for fact in &context.director_facts {
            let visibility = match fact.visibility {
                DirectorVisibility::None => "none",
                DirectorVisibility::PublicImmediately => "public_immediately",
                DirectorVisibility::HiddenUntilReveal => "hidden_until_reveal",
            };
            let _ = writeln!(
                output,
                "- id={} kind={:?} visibility={} question={} fact={} reveal_condition={}",
                fact.decision_id,
                fact.kind,
                visibility,
                fact.question,
                fact.fact,
                or_none(&fact.reveal_condition)
            );
        }
        output.push_str(
            "\n标记为 hidden_until_reveal 的事实只用于维持世界因果。若已提交对话尚未满足揭晓条件，只有亲历该事实或作出该选择的人物可以据此行动；不得让其他人物无来源地知道，也不得直接向用户泄露。",
        );
    }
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

pub fn director_input(
    ambient_check_due: bool,
    turns_since_last_ambient_roll: Option<u64>,
) -> String {
    format!(
        "## Director Runtime 状态\n\nambient_check_due = {ambient_check_due}\nturns_since_last_ambient_roll = {}\n\n只执行 Director prompt 定义的随机判定并返回结构化结果。",
        turns_since_last_ambient_roll.map_or_else(|| "never".into(), |turns| turns.to_string())
    )
}

pub fn director_repair_instructions(decision: &DirectorDecision) -> String {
    let Some(fact) = decision.selected_fact.as_deref() else {
        return String::new();
    };
    let visibility = match decision.result.visibility {
        DirectorVisibility::None => "none",
        DirectorVisibility::PublicImmediately => "public_immediately",
        DirectorVisibility::HiddenUntilReveal => "hidden_until_reveal",
    };
    let mut output = format!(
        "## [director]\n\n外部随机数已经完成一次不可重掷的 canonical 判定。\n类型：{:?}\n问题：{}\n抽中事实：{}\n可见性：{}\n揭晓条件：{}\n\n",
        decision.result.kind,
        decision.result.question,
        fact,
        visibility,
        or_none(&decision.result.reveal_condition)
    );
    if decision.result.visibility == DirectorVisibility::HiddenUntilReveal {
        output.push_str(
            "当前事实默认只作为隐藏世界状态。事实涉及的 NPC 可以依照自己已经作出的选择行动，但除非本轮已经实际满足揭晓条件，否则不得直接向用户说出答案、让无关人物无来源地知道答案，或加入只有公开答案才能给出的确定线索。必须让当前可见现象与该事实相容。\n",
        );
        if decision.result.kind == crate::runtime_types::DirectorKind::BehaviorChoice {
            output.push_str(
                "该事实只固定相关 NPC 在这一次局部情境中的选择，不得推广为固定习惯、职责或人格变化；候选未规定的后续反应仍由 Writer 表演。\n",
            );
        }
    } else if decision.result.kind == crate::runtime_types::DirectorKind::BehaviorChoice {
        output.push_str(
            "抽中事实是相关 NPC 在这一次局部情境中的具体选择。让该选择通过本轮可见的行动、结果或明确意图成立；不得改写成不同选项，也不得把它推广为固定习惯、职责或人格变化。候选未规定的人物反应仍由 Writer 表演。\n",
        );
    } else {
        output.push_str(
            "让该事实在本轮成为可观察的实际变化，不得忽略、重掷、软化成没有发生或替换为其他结果。\n",
        );
    }
    output.push_str(
        "不得把随机结果扩张到候选没有决定的内容。不得替嘉祥新增发言、主动选择、亲密同意或承诺。",
    );
    output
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
        ArchivedTurn, AuditResult, ContextDraft, DirectorFact, DirectorKind, DirectorVisibility,
        Session, TranscriptTurn, TurnDraft,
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
            director_facts: Vec::new(),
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
    fn canonical_director_state_is_in_shared_cache_prefix() {
        let mut context = context();
        context.director_facts.push(DirectorFact {
            decision_id: "decision-1".into(),
            turn_id: "turn-1".into(),
            kind: DirectorKind::BehaviorChoice,
            question: "她们私下决定如何分组？".into(),
            fact: "红豆与枫决定先去露台等其他人。".into(),
            visibility: DirectorVisibility::HiddenUntilReveal,
            reveal_condition: "嘉祥来到露台时".into(),
        });

        let prefix = context_cache_prefix(&context);
        assert!(prefix.contains("红豆与枫决定先去露台等其他人。"));
        assert!(prefix.contains("hidden_until_reveal"));
        assert!(prefix.contains("嘉祥来到露台时"));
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
