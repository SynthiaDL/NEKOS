use std::fmt::Write as _;

use crate::prompt_config::DirectorPrompt;
use crate::runtime_types::{
    AuditResult, ContextDraft, DirectorDecision, DirectorVisibility, TranscriptTurn, TurnDraft,
};

pub fn context_cache_prefix(context: &ContextDraft) -> String {
    context_cache_prefix_with_facts(context, true)
}

/// Writer context omits social Director records because their visible content is already
/// present in the role-preserving transcript. Repeating those narrative summaries as user
/// supplied world state both biases the Writer and can make provider safety classifiers treat
/// prior model output as a fresh user request. Objective contingency facts remain canonical.
pub fn writer_context_cache_prefix(context: &ContextDraft) -> String {
    context_cache_prefix_with_facts(context, false)
}

fn context_cache_prefix_with_facts(context: &ContextDraft, include_social: bool) -> String {
    let mut output = String::new();
    output.push_str("## 主控人物\n\n");
    output.push_str(&context.session.player_character);
    output.push_str("\n\n## Session 追加设定（可选）\n\n");
    output.push_str(or_none(&context.character_canon));
    output.push_str("\n\n## 场景前情\n\n");
    output.push_str(or_none(&context.scene_context));
    output.push_str("\n\n## 已提交 Director 世界状态\n\n");
    let facts = context
        .director_facts
        .iter()
        .filter(|fact| include_social || fact.social_metadata.is_none())
        .collect::<Vec<_>>();
    if facts.is_empty() {
        output.push_str("（无）");
    } else {
        for fact in facts {
            let visibility = match fact.visibility {
                DirectorVisibility::None => "none",
                DirectorVisibility::PublicImmediately => "public_immediately",
                DirectorVisibility::HiddenUntilReveal => "hidden_until_reveal",
                DirectorVisibility::Progressive => "progressive",
            };
            let _ = writeln!(
                output,
                "- id={} kind={:?} visibility={} known_by={} question={} fact={} reveal_condition={}",
                fact.decision_id,
                fact.kind,
                visibility,
                if fact.known_by.is_empty() {
                    "（无）".to_owned()
                } else {
                    fact.known_by.join("、")
                },
                fact.question,
                fact.fact,
                or_none(&fact.reveal_condition)
            );
            if let Some(metadata) = &fact.social_metadata
                && let Some(beat) = &metadata.selected_beat
            {
                let _ = writeln!(
                    output,
                    "  social edge={:?} shape={:?} thread_action={:?} thread_id={} initiators={} targets={}",
                    beat.edge_kind,
                    beat.shape,
                    beat.thread_action,
                    or_none(&beat.thread_id),
                    beat.initiators.join("、"),
                    beat.targets.join("、")
                );
                let _ = writeln!(
                    output,
                    "  novelty={:?} character_basis={}",
                    beat.novelty,
                    serde_json::to_string(&beat.character_basis)
                        .expect("character basis is serializable")
                );
            }
        }
        output.push_str(
            "\nhidden_until_reveal 的事实只用于维持世界因果，只有 known_by 中的人物可以据此行动；progressive 的排列只能随实际机制逐项揭晓。不得让其他人物无来源地知道，也不得向用户提前泄露。",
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
    let mut output = writer_context_cache_prefix(context);
    output.push_str(&anchored_transcript_input(context, through));
    output
}

pub fn writer_tail(
    context: &ContextDraft,
    _after: usize,
    user_input: &str,
    options_enabled: bool,
) -> String {
    let mut output = String::new();
    let _ = write!(
        output,
        "## 当前时间\n\n{}\n\n## 本轮用户输入\n\n{}\n\n## 任务\n\n若本轮输入只延续已有动作且没有实际改变人物处境，不要重置互动焦点，继续上一拍的局部往返；同一人物可以再次发言。写完这一互动拍并在稳定交接点结束，不要追加只用于概括现场、指导嘉祥或交还控制权的收尾块。返回经过分钟数与正文。",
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
        "\n\n## 返修模式\n\n下面是待修订稿和必须执行的修复说明。执行范围受控的返修：解决修复说明指出的问题，并允许为自然整合修复而改写相邻句段、调整句序或段落结构。不得无关地新增、删除或实质改变原稿中的事实与动作、人物意图和判断、态度与情绪强度、关系指向、笑点、个性化表现及必要结果；但不要求逐句或逐字复原，语义与人物功能等价的换词、概括、重组和衔接调整不算改坏。为彻底消除被指出的同一问题模式，可以删除、合并或重写直接相关的完整句段。返回连贯自然的完整修订结果。\n\n### 待修订稿\n\n<draft>\n{draft}\n</draft>\n\n### 修复说明\n\n{instructions}"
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

pub fn director_input(config: &DirectorPrompt, retry: Option<&str>) -> String {
    let mut output = format!(
        "## Contingency Runtime 状态\n\nplan_version = 2\nmax_contingency_nodes = {}\nmax_options = {}\n\n只规划初稿中真实未定的外部条件、随机机制或行动结果。",
        config.max_contingency_nodes, config.max_options,
    );
    if let Some(retry) = retry {
        output.push_str("\n\n## Director 重做要求\n\n只重做“本轮仅重做”指定的 lane；其余 lane 已保留，返回空的对应 lane。累计拒绝记录仅作为黑名单，不用于扩大重做范围。不得再次提供被拒绝的事实。\n\n");
        output.push_str(retry);
    }
    output.push_str("\n本次顶层只输出 contingencies，不输出 version 或 social。前置人物侧面选择不属于本次重新规划范围。\n");
    output
}

pub fn director_repair_instructions(decision: &DirectorDecision) -> String {
    director_constraint_instructions(decision, true)
}

pub fn director_audit_instructions(decision: &DirectorDecision) -> String {
    director_constraint_instructions(decision, false)
}

fn director_constraint_instructions(decision: &DirectorDecision, canonical: bool) -> String {
    if let Some(mut packet) = crate::facets::packet(decision) {
        // Writer and other specialists need only the selected purpose, not a menu of alternatives.
        packet
            .as_object_mut()
            .unwrap()
            .remove("observation_catalog");
        let status = if canonical {
            "已通过审查；只检查实现，不重新评价或取消选择。"
        } else {
            "provisional；审查权限以专项为准。director_fulfillment 可否决方向与计划的语义错配；其他专项维持原否决门槛，drift 不得否决。"
        };
        return format!(
            "## 人物方向选择包\n{status}\n{}\n自然实现 goal；action 可以改写。若 need_stance 与 other_stance 非空，它们是本轮选中的演出态度：正文采用该关系行动时，在自然对白或动作中保留人物对自身驱动及他人的处理方式，不能只完成相似活动；不逐字解释字段，也不为证明落实而夸张表演。允许混合动机、害羞、逞强、强势邀请及旁人自然接话，但不能让这些覆盖选中态度。不替嘉祥决定；未选中方向不要求补齐。若有 selected_interaction，沿用其焦点与主要互动对象，不把NPC关系转写成争取嘉祥。规划中的回应依据是待核对摘要，不是新增历史事实。",
            serde_json::to_string(&packet).unwrap()
        );
    }
    let Some(fact) = decision.selected_fact.as_deref() else {
        return String::new();
    };
    let visibility = match decision.result.visibility {
        DirectorVisibility::None => "none",
        DirectorVisibility::PublicImmediately => "public_immediately",
        DirectorVisibility::HiddenUntilReveal => "hidden_until_reveal",
        DirectorVisibility::Progressive => "progressive",
    };
    let known_by = if decision.result.known_by.is_empty() {
        "（当前在场人物无人因该判定自动知情）".to_owned()
    } else {
        decision.result.known_by.join("、")
    };
    let authority = if canonical {
        "此结果已经通过审查并成为不可重掷的 canonical 判定。"
    } else {
        "此结果仍是 provisional。Director 否决权限及允许的 lane 以本次专项为准；本段不授予额外权限，response_selection_drift 始终不得否决。仅在专项有权否决且事实本身无论怎样表达都必然违规时，才在 director_rejections 中按 decision_id 否决。若可通过正文实现方式修复，则不得否决，只按普通返修处理。"
    };
    let mut output = format!(
        "## [director decision_id={}]\n\n{}\n类型：{:?}\n问题：{}\n抽中事实：{}\n披露方式：{}\n当前知情者：{}\n揭晓条件：{}\n\n",
        decision.id,
        authority,
        decision.result.kind,
        decision.result.question,
        fact,
        visibility,
        known_by,
        or_none(&decision.result.reveal_condition)
    );
    if decision.result.kind == crate::runtime_types::DirectorKind::RelationshipInitiative {
        if let Some(metadata) = &decision.result.social_metadata
            && let Some(beat) = &metadata.selected_beat
        {
            let _ = writeln!(
                output,
                "社会动作：edge={:?} novelty={:?} shape={:?} thread_action={:?} thread_id={}。moment 可在本轮完成；thread 必须按其动作开启、推进、修改或结束。不得替嘉祥回应、同意、移动、改变路线或作出承诺。",
                beat.edge_kind,
                beat.novelty,
                beat.shape,
                beat.thread_action,
                or_none(&beat.thread_id)
            );
            let _ = writeln!(
                output,
                "行动依据 character_basis={}。这是 Director 提出的动机依据；审查时核对其与共同指南和当前情境是否相容，实现时保留相容依据，不扩张为新的历史事实。",
                serde_json::to_string(&beat.character_basis)
                    .expect("character basis is serializable")
            );
            if canonical {
                if metadata.proposal_status
                    == crate::runtime_types::SocialProposalStatus::AdoptWriter
                {
                    output.push_str("该动作来自已通过审查的 Writer 初稿；若本轮因其他问题返修，保留其实质关系功能，不要重复再写一次。\n");
                } else {
                    output.push_str("让当事人本轮实际完成该 moment，或使该 thread 动作公开可见成立；不得只在旁白中说明存在此计划。\n");
                }
            }
        }
    } else if decision.result.visibility == DirectorVisibility::HiddenUntilReveal {
        output.push_str(
            "当前事实只作为隐藏世界状态。只有“当前知情者”可以据此行动；除非本轮实际满足揭晓条件，否则不得直接向用户公开答案、让其他人物无来源地知道答案，或加入只有公开答案才能给出的确定线索。人物此前的预测仍只是预测，可以正确也可以错误。\n",
        );
    } else if decision.result.visibility == DirectorVisibility::Progressive {
        output.push_str(
            "这是已经固定的完整顺序，但只能随实际机制逐项揭晓。每完成一次抽取或步骤，只公开排列中的下一项；不得提前泄露后续项或重新洗牌。\n",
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
    instruction: &str,
    repair_instructions: &str,
    original: &TurnDraft,
    previous: &TurnDraft,
    revised: &TurnDraft,
) -> String {
    let original = serde_json::to_string_pretty(original).expect("turn draft is serializable");
    let previous = serde_json::to_string_pretty(previous).expect("turn draft is serializable");
    let revised = serde_json::to_string_pretty(revised).expect("turn draft is serializable");
    format!(
        "## 终验任务\n\n{instruction}\n\n## 原修复说明\n\n{repair_instructions}\n\n## 最初 Writer 候选\n\n<original_draft>\n{original}\n</original_draft>\n\n## 本轮返修前稿\n\n<previous_draft>\n{previous}\n</previous_draft>\n\n## 修订稿\n\n<draft>\n{revised}\n</draft>"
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
        corrector_shared_input, recent_transcript_input, repair_instructions, verification_input,
        writer_cache_prefix, writer_tail,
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
            known_by: vec!["红豆".into(), "枫".into()],
            reveal_condition: "嘉祥来到露台时".into(),
            social_metadata: None,
        });

        let prefix = context_cache_prefix(&context);
        assert!(prefix.contains("红豆与枫决定先去露台等其他人。"));
        assert!(prefix.contains("hidden_until_reveal"));
        assert!(prefix.contains("嘉祥来到露台时"));
    }

    #[test]
    fn repair_instructions_preserve_only_failing_audits_in_order() {
        let pass = AuditResult {
            performed_directions: Vec::new(),
            requires_revision: false,
            review: "通过。".into(),
            elapsed_minutes: None,
            director_rejections: Vec::new(),
        };
        let first = AuditResult {
            performed_directions: Vec::new(),
            requires_revision: true,
            review: "修复连续性。".into(),
            elapsed_minutes: Some(8),
            director_rejections: Vec::new(),
        };
        let second = AuditResult {
            performed_directions: Vec::new(),
            requires_revision: true,
            review: "降低触发频率。".into(),
            elapsed_minutes: None,
            director_rejections: Vec::new(),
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

        let input = verification_input(
            "检查返修范围。",
            "只修复手机位置。",
            &original,
            &previous,
            &revised,
        );

        assert!(input.contains("## 最初 Writer 候选"));
        assert!(input.contains("时雨和哥哥的单人合照也像画一样呢"));
        assert!(input.contains("## 本轮返修前稿"));
        assert!(input.contains("## 修订稿"));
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
            performed_directions: Vec::new(),
            requires_revision: true,
            review: "补足拿回手机的动作，保留合照笑点。".into(),
            elapsed_minutes: None,
            director_rejections: Vec::new(),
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
    fn provisional_instructions_preserve_specialist_veto_limits() {
        let decision = serde_json::from_value(serde_json::json!({
            "id": "decision-1", "session_id": "session", "request_id": "request",
            "attempt_id": "attempt", "linked_turn_id": null,
            "raw_roll": 1, "selected_option_id": "available", "selected_fact": "商店有货。",
            "result": {
                "outcome": "roll", "kind": "external_contingency",
                "question": "有货吗？", "surface_fact": "商店营业。",
                "reveal_condition": "immediate", "visibility": "public_immediately",
                "policy_basis": [], "reason": "库存未定。", "options": []
            }
        }))
        .unwrap();
        let prompts =
            crate::prompt_config::PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
        let provisional = super::director_audit_instructions(&decision);
        for audit in &prompts.corrector.audits {
            let input = format!("{}\n{}", super::audit_input(&audit.question), provisional);
            assert!(input.contains("否决权限及允许的 lane 以本次专项为准"));
            assert!(input.contains("response_selection_drift 始终不得否决"));
            if audit.name == "response_selection_drift" {
                assert!(input.contains("不输出 director_rejections"));
            }
        }
        let accepted = super::director_repair_instructions(&decision);
        assert!(accepted.contains("不可重掷的 canonical 判定"));
        assert!(!accepted.contains("此结果仍是 provisional"));
    }

    #[test]
    fn fulfillment_keeps_plan_veto_separate_from_optional_performance() {
        let prompts =
            crate::prompt_config::PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
        let question = &prompts
            .corrector
            .audits
            .iter()
            .find(|a| a.name == "director_fulfillment")
            .unwrap()
            .question;
        assert!(question.contains("只有 goal、非空 stance 或 action 的计划本身违反 definition"));
        assert!(question.contains("只要求 Writer 局部返修，director_rejections 必须为 []"));
        assert!(question.contains("正文未采用方向则允许通过"));
    }

    #[test]
    fn social_character_basis_reaches_audits_writer_and_history() {
        let decision: crate::runtime_types::DirectorDecision = serde_json::from_value(serde_json::json!({
            "id": "decision-social", "session_id": "s", "request_id": "r", "attempt_id": "a",
            "linked_turn_id": null, "raw_roll": null, "selected_option_id": "music",
            "selected_fact": "枫邀请嘉祥听音乐。",
            "result": {
                "outcome": "roll", "kind": "relationship_initiative", "resolution": "none",
                "question": "社会动作", "surface_fact": "", "reveal_condition": "immediate",
                "visibility": "public_immediately", "policy_basis": [], "reason": "音乐兴趣",
                "options": [], "social_metadata": {
                    "proposal_status": "adopt_writer", "hazard_before": 0, "hazard_after": 0,
                    "roll_trace": [], "selected_beat": {
                        "id": "music", "fact": "枫邀请嘉祥听音乐。", "initiators": ["枫"],
                        "targets": ["嘉祥"], "edge_kind": "player_npc", "novelty": "character_revealing",
                        "shape": "thread", "thread_action": "open", "thread_id": "decision-social",
                        "character_basis": ["枫希望分享自己的音乐审美"]
                    }
                }
            }
        })).unwrap();
        let mut context = context();
        context.director_facts.push(DirectorFact {
            decision_id: decision.id.clone(),
            turn_id: "turn-1".into(),
            kind: decision.result.kind.clone(),
            visibility: decision.result.visibility.clone(),
            known_by: Vec::new(),
            question: decision.result.question.clone(),
            fact: decision.selected_fact.clone().unwrap(),
            reveal_condition: "immediate".into(),
            social_metadata: decision.result.social_metadata.clone(),
        });
        for input in [
            super::director_audit_instructions(&decision),
            super::director_repair_instructions(&decision),
            context_cache_prefix(&context),
        ] {
            assert!(input.contains("枫希望分享自己的音乐审美"));
            assert!(input.contains("CharacterRevealing"));
        }
        // Committed social summaries still stay out of the Writer history prefix.
        assert!(!super::writer_context_cache_prefix(&context).contains("character_basis"));
        // The accepted purpose must survive both initial and follow-up verification inputs.
        let prompts =
            crate::prompt_config::PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
        let repair = super::director_repair_instructions(&decision);
        let followup = super::verification_repair_instructions(&repair, "保留枫分享音乐的目的。");
        let draft = TurnDraft {
            elapsed_minutes: 1,
            narrative: "枫：想让你听听我喜欢的这首歌。".into(),
            options: Vec::new(),
        };
        for instructions in [&repair, &followup] {
            let input = verification_input(
                &prompts.corrector.verification,
                instructions,
                &draft,
                &draft,
                &draft,
            );
            assert!(input.contains("枫希望分享自己的音乐审美"));
            assert!(input.contains("旧版已接受的社会事实仍按事实连续性保留"));
            assert!(input.contains("不重评计划合法性或重新选择方向"));
            assert!(input.contains("未采用不构成返修理由，也不重抽"));
            assert!(!input.contains("通过时必须包含选中方向"));
        }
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
