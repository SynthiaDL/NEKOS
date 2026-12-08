//! Read-only views of the committed drama state.
use nekos::Result;
use nekos::components::planning::drama::Direction;
use nekos::components::planning::drama::DramaState;
use nekos::components::planning::drama::events::{
    ComedyBeatMode, EnvironmentTier, EnvironmentTriggerKind, Hook, HookStatus, WishStatus,
    WishSurfaceMode,
};
use serde_json::{Value, json};
use strum::VariantArray;

const USAGE: &str = "用法：:debug drama [draw|history|json|show <id>]";

pub(super) fn format(
    state: Option<&DramaState>,
    turn: usize,
    view: Option<&super::command::DramaAction>,
) -> Result<String> {
    let Some(state) = state else {
        return Ok("Drama 未启用".into());
    };
    match view {
        None => summary(state, turn),
        Some(super::command::DramaAction::Draw) => Ok(draw(state, turn, true)),
        Some(super::command::DramaAction::History) => history(state),
        Some(super::command::DramaAction::Json) => {
            let ages: Vec<_> = state
                .directions()
                .map(|d| {
                    json!({
                        "id": d.core.id,
                        "committed_rounds": (turn + 1).saturating_sub(d.core.created_turn),
                        "unrealized": d
                            .core
                            .selections
                            .iter()
                            .filter(|s| !d.core.is_realized(s))
                            .collect::<Vec<_>>(),
                    })
                })
                .collect();
            Ok(serde_json::to_string_pretty(
                &json!({"drama":state,"direction_debug":ages}),
            )?)
        }
        Some(super::command::DramaAction::Show(id)) => detail(state, id),
    }
}

fn field(out: &mut String, label: &str, value: &str, depth: usize) {
    let indent = "  ".repeat(depth);
    out.push_str(&indent);
    out.push_str(label);
    out.push('：');
    // Bound line length without depending on ANSI colors or terminal APIs. Treat
    // non-ASCII scalars conservatively as two columns; preserve explicit newlines.
    let mut width = 0;
    for ch in value.chars() {
        let size = if ch.is_ascii() { 1 } else { 2 };
        if ch == '\n' || width + size > 76 {
            out.push('\n');
            out.push_str(&indent);
            out.push_str("  ");
            width = 0;
            if ch == '\n' {
                continue;
            }
        }
        out.push(ch);
        width += size;
    }
    out.push('\n');
}

fn label(key: &str) -> &str {
    match key {
        "turn" => "轮次",
        "status" => "状态",
        "actor" => "人物",
        "actors" => "人物 / 候选",
        "candidates" => "候选",
        "weights" => "权重",
        "chosen" => "选中项",
        "facet" => "侧面",
        "facet_id" => "侧面 ID",
        "description" => "说明",
        "direction_id" => "方向 ID",
        "selections" => "选中表现",
        "realization" => "表现方式",
        "realizations" => "最终选中表现",
        "characterization" => "具体表现",
        "characterizations" => "具体表现抽选",
        "reason" => "原因",
        "skip" => "跳过原因",
        "pressure_before" => "压力（之前）",
        "pressure_after" => "压力（之后）",
        "cooldown_before" => "冷却（之前）",
        "cooldown_after" => "冷却（之后）",
        "increment" => "压力增量",
        "probability" => "触发概率",
        "roll" => "触发骰点",
        "activity_coupling" => "活动耦合",
        "current_step" => "当前步骤",
        "strong_coupling" => "强耦合",
        "counterpart_selection" => "对象采样策略",
        "counterpart_weights" => "对象抽签权重",
        "weight_sources" => "核心资格来源（不表示本轮一定加权）",
        "base_weights" => "忙碌折算前权重",
        "busy_multipliers" => "忙碌倍率（千分比）",
        "bias_applied" => "已应用核心占比",
        "targets" => "对象候选（空值为独自表现）",
        "partner_pairs" => "采样搭档配对",
        "include_player" => "包含当前玩家",
        "core_share" => "每个核心对象的命名权重占比",
        "casting" => "人物与侧面抽选",
        "draws" => "抽选步骤",
        "cast_size_roll" => "人数骰点",
        "actor_weights" | "owner_weights" => "人物权重",
        "actor_roll" | "owner_roll" => "人物骰点",
        "facets" => "侧面候选",
        "facet_weights" => "侧面权重",
        "facet_roll" => "侧面骰点",
        "filtered_eligibility" => "筛选后资格",
        "eligibility" => "资格",
        "exclusions" => "排除项",
        "available" => "可抽选",
        "present" => "在场",
        "active_facets" => "正在表现的侧面",
        "diversity_weights" => "多样性权重",
        "draw_departure_permissions" => "自主转向与离场",
        "turn_away" => "可转向",
        "leave_scene" => "可离场",
        "kept_in_scene" => "留在场景的人物",
        "assessment" => "识别结果",
        "evidence" => "证据",
        "realized" => "已兑现",
        "created_turn" => "创建轮次",
        "created_at" => "创建时间",
        "opening" => "喜剧包袱核",
        "mode" => "模式",
        "buildup" => "蓄势铺垫",
        "punch" => "核心爆点",
        "aftershock" => "爆点反响",
        "cue" => "回收切入",
        "selection_actors" | "owner" => "发起人物",
        "unresolved" => "待回应事项",
        "facet_comedy" => "侧面喜剧抽签",
        "eligible" => "具备喜剧资格",
        "requested" => "命中喜剧",
        "counterpart" => "对象",
        "scale" => "规模",
        "relation" => "关系",
        "required" => "必需对象",
        "player_dependent" => "依赖玩家",
        "stays_in" => "所在活动",
        "impact" => "表现规模限制",
        "boundary" => "边界",
        "characters" => "适用人物",
        "exit" => "退出类型",
        "direction" => "方向详情",
        "cause" => "起因",
        "turn_tone" => "回合基调",
        "reactive_comedy" => "反应式吐槽抽选",
        "gate" => "门控结果",
        "tone_category" => "语境分类",
        "triggered" => "命中触发",
        "matter" => "事项",
        "changes" => "已发生变化",
        "source_direction" => "来源方向",
        "player_dependency" => "玩家依赖",
        "proposal" => "伏笔提案",
        "detail" => "细节",
        "earliest_time" => "最早时间",
        "existing_evidence" => "已有证据",
        "ready_since" => "可回收起始轮",
        "payoff_backoff_until_turn" => "回收退避截止轮",
        "payoff_miss_count" => "回收未落地次数",
        "last_setup_turn" => "上次伏笔扫描轮次",
        "persona_facets" => "侧面重复度",
        "environment" => "外生环境抽选",
        "trigger_kind" => "触发时机",
        "departure_tier" => "偏离度档位",
        "condition" => "现场实况",
        "sensory_details" => "感官锚点",
        "tier_probability" => "罕见档概率",
        "tier_roll" => "档位骰点",
        "environment_pressure" => "环境压力",
        "environment_cooldown_remaining" => "环境冷却剩余",
        "selected_environment" => "本轮待展开环境",
        "pending_environment_review" => "待核验环境",
        "recent_realized_environments" => "近期已落地环境",
        "environment_performed" => "环境是否落地",
        "wish" => "人物愿望",
        "wishes" => "愿望池与历史",
        "selected_wish" => "本轮待展开愿望",
        "wish_pressure" => "愿望压力",
        "wish_cooldown_remaining" => "愿望浮现冷却剩余",
        "last_wish_generation_turn" => "上次愿望生成轮次",
        "wish_performed" => "愿望是否落地",
        "evaluations" => "逐条愿望判定",
        "verdict" => "判定结论",
        "surface_mode" => "浮现方式",
        "preferred_partner" => "倾向搭档",
        "origin_turn" => "生成轮次",
        "surfaced_turn" => "浮现轮次",
        "unperformed_attempts" => "未采纳次数",
        "closed_reason" => "关闭/过期原因",
        "aged_expired_ids" => "超时过期愿望",
        "gate_expired_ids" => "门控过期愿望",
        "filtered_out_ids" => "在场校验过滤愿望",
        "selected_wish_id" => "选中愿望 ID",
        "pick_roll" => "抽中骰点",
        "seed" => "三元组抽签种子",
        "owners" => "候选人物",
        "partners" => "候选搭档（空值为独自）",
        "partner_weights" => "搭档权重",
        "partner_roll" => "搭档骰点",
        "allow_solo" => "允许独自",
        "source_turn" => "来源轮次",
        "enabled" => "启用",
        "id" => "ID",
        "wish_id" => "愿望 ID",
        _ => key,
    }
}

fn translated(value: &str) -> &str {
    match value {
        "pending" => "待展开",
        "active" => "进行中",
        "paused" => "暂停",
        "waiting" => "等待",
        "completed" => "完成",
        "interrupted" => "中断",
        "superseded" => "被替换",
        "proposed" => "已提议",
        "established" => "已成立",
        "ready" => "可回收",
        "recovered" => "已回收",
        "invalidated" => "已失效",
        "single_beat" => "单拍",
        "multi_beat" => "多拍",
        "participation" => "参与",
        "interaction" => "互动",
        "mostly_repeating" => "大多重复",
        "mostly_changing" => "大多变化",
        "cooldown" => "冷却中",
        "ready payoff takes priority" | "ready_payoff_priority" => "可回收伏笔优先",
        "reactive comedy takes priority" | "reactive_comedy_priority" => "反应式吐槽优先",
        "high_pressure_ordinary_priority" => "高压普通抽签优先",
        "comedy_escalation_priority" => "连续回加码优先",
        "explicit player rejection/prohibition" | "explicit_player_block" => "玩家明确拒绝或禁止",
        "direction capacity full" => "方向容量已满",
        "no cast actor has a legal counterpart in her scene" => "所选人物在所在场景均无合法对象",
        "entry" => "入场定调",
        "mid_scene" => "中途推进",
        "none" => "无",
        "everyday" => "日常分化",
        "offbeat" => "罕见反常",
        "gate_rejected" => "门控静默",
        "turn_tone_blocked" => "回合基调拦截",
        "turn_tone_not_run" => "回合基调未运行",
        "active_running_gag" => "已有活跃连续笑点",
        "no_non_player_npc" => "前台无非玩家角色",
        "required_actor_offscreen" => "必须回应对象已离屏",
        "scene_transition" => "本轮发生转场或跳时",
        "riffable" => "可吐槽接梗",
        "light_banter" => "日常轻松拌嘴",
        "romantic_intimacy" => "私密温存",
        "quiet_comfort" => "温和舒缓",
        "serious_coordination" => "严肃正事",
        "routine_neutral" => "日常平缓",
        "owner_offscreen" => "发起人离屏",
        "busy_or_blocked" => "气氛或工序拦截",
        "premise_mismatch" => "前提冲突",
        "configured_partner" => "配置搭档",
        "current_player" => "当前会话玩家",
        "ordinary" => "普通对象",
        "solo" => "独自表现",
        "core_partner_bias" => "核心对象占比",
        "uniform" => "等权",
        "environment intervention takes priority" | "environment_priority" => "环境变数优先",
        "character wish takes priority" => "人物愿望优先",
        "dormant" => "休眠",
        "surfaced" => "已浮现",
        "realized" => "已兑现",
        "expired" => "已过期",
        "act_now" => "立即实行",
        "mention_ahead" => "顺势提及",
        "wish_cooldown" => "愿望冷却中",
        "strong_activity_coupling" => "活动强耦合",
        "filtered_out_by_foreground" => "终态在场校验过滤",
        "gate_not_run" => "门控未运行",
        "probability_roll" => "概率骰点未命中",
        "closed_in_narrative" => "正文自然收束",
        "resolved" => "已收束",
        "hard_max_beats" => "达到上限拍数",
        "unperformed" => "未在正文落地",
        "escalation_drop" => "加码评估主动收手",
        _ => value,
    }
}

fn scalar<'a>(value: &'a Value, key: &str) -> std::borrow::Cow<'a, str> {
    match value {
        Value::Null if key == "targets" => "独自表现".into(),
        Value::Null if matches!(key, "partners" | "preferred_partner") => "独自".into(),
        Value::Null => "未记录".into(),
        Value::String(s)
            if matches!(
                key,
                "status"
                    | "exit"
                    | "skip"
                    | "reason"
                    | "end_reason"
                    | "scale"
                    | "relation"
                    | "persona_facets"
                    | "trigger_kind"
                    | "departure_tier"
                    | "weight_sources"
                    | "mode"
                    | "surface_mode"
                    | "tone_category"
                    | "verdict"
            ) =>
        {
            translated(s).into()
        }
        Value::String(s) => {
            if s.is_empty() {
                "无".into()
            } else {
                s.as_str().into()
            }
        }
        Value::Bool(b) => if *b { "是" } else { "否" }.into(),
        _ => value.to_string().into(),
    }
}

/// A readable lossless field tree for details, with original unknown keys retained.
fn tree(out: &mut String, key: &str, value: &Value, depth: usize) {
    match value {
        Value::Object(map) if !map.is_empty() => {
            field(out, label(key), "", depth);
            for (k, v) in map {
                tree(out, k, v, depth + 1);
            }
        }
        Value::Array(items) if !items.is_empty() => {
            if items.iter().all(|v| !v.is_object() && !v.is_array()) {
                field(
                    out,
                    label(key),
                    &items
                        .iter()
                        .map(|v| scalar(v, key))
                        .collect::<Vec<_>>()
                        .join("、"),
                    depth,
                );
            } else {
                field(out, label(key), "", depth);
                for (i, v) in items.iter().enumerate() {
                    tree(out, &format!("[{}]", i + 1), v, depth + 1);
                }
            }
        }
        Value::Object(_) | Value::Array(_) => field(out, label(key), "无", depth),
        _ => field(out, label(key), &scalar(value, key), depth),
    }
}

fn direction(out: &mut String, d: &Direction, turn: usize) -> Result<()> {
    let e = &d.core;
    let status = serde_json::to_value(&e.status)?;
    field(
        out,
        &e.id,
        &format!(
            "{} · 已提交 {} 轮",
            scalar(&status, "status"),
            (turn + 1).saturating_sub(e.created_turn)
        ),
        1,
    );
    for s in &e.selections {
        field(
            out,
            "人物 / 侧面",
            &format!("{} / {}", s.actor, s.facet.id),
            2,
        );
        field(out, "侧面说明", &s.facet.description, 3);
        let r = serde_json::to_value(&s.realization)?;
        for key in [
            "scale",
            "relation",
            "counterpart",
            "required",
            "player_dependent",
        ] {
            tree(out, key, &r[key], 3);
        }
        field(
            out,
            "具体表现",
            s.characterization
                .as_ref()
                .map_or("未记录", |c| c.characterization.as_str()),
            3,
        );
        if let Some(activity) = &s.stays_in {
            field(out, "所在活动", activity, 3);
        }
        let turns: std::collections::BTreeSet<_> = e
            .evidence
            .iter()
            .filter(|v| s.is_realized_by(v))
            .filter_map(|v| v.turn)
            .collect();
        let text = if turns.is_empty() {
            "暂无已提交轮次证据".into()
        } else {
            turns
                .iter()
                .map(|t| format!("第 {t} 轮"))
                .collect::<Vec<_>>()
                .join("、")
        };
        field(out, "兑现证据", &text, 3);
    }
    if let Some(opening) = d.pending_opening() {
        let mode_label = match opening.mode {
            ComedyBeatMode::Closing => "收束包袱 (closing)",
            ComedyBeatMode::Volley => "传球加码 (volley)",
        };
        field(out, "喜剧包袱核", "", 2);
        field(out, "模式", mode_label, 3);
        field(out, "蓄势铺垫", &opening.buildup, 3);
        field(out, "核心爆点", &opening.punch, 3);
        field(
            out,
            "爆点反响",
            opening.aftershock.as_deref().unwrap_or("无（单发收束）"),
            3,
        );
        if let Some(unresolved) = opening.unresolved.as_deref() {
            field(out, "待回应事项", unresolved, 3);
        }
    }
    Ok(())
}

fn hook_line(out: &mut String, h: &Hook, committed_time: Option<&str>) -> Result<()> {
    let dormant_tag = if committed_time.is_some_and(|now| h.is_time_dormant(now)) {
        "（定时休眠）"
    } else {
        ""
    };
    field(
        out,
        &h.id,
        &format!(
            "{}{dormant_tag} · 第 {} 轮（{}）",
            scalar(&serde_json::to_value(h.status)?, "status"),
            h.created_turn,
            h.created_at
        ),
        1,
    );
    field(out, "细节", &h.proposal.detail, 2);
    if let Some(earliest) = h.proposal.earliest_time.as_deref() {
        field(out, "最早时间", earliest, 2);
    }
    if h.payoff_miss_count > 0 || h.payoff_backoff_until_turn.is_some() {
        let backoff = h
            .payoff_backoff_until_turn
            .map_or_else(|| "无".into(), |t| format!("第 {t} 轮"));
        field(
            out,
            "回收退避",
            &format!("未落地 {} 次 · 截止 {}", h.payoff_miss_count, backoff),
            2,
        );
    }
    Ok(())
}

fn summary(s: &DramaState, turn: usize) -> Result<String> {
    let mut out = format!(
        "Drama · 已提交 {turn} 轮\n\n当前创作方向（{}）\n",
        s.directions().count()
    );
    if s.directions().next().is_none() {
        field(&mut out, "方向", "无", 1);
    }
    for d in s.directions() {
        direction(&mut out, d, turn)?;
    }
    out.push_str("\n伏笔\n");
    let now = s.decided_at.as_deref();
    field(
        &mut out,
        "活跃伏笔数",
        &s.creative.active_hook_count(now).to_string(),
        1,
    );
    let scheduled = s.creative.scheduled_hook_count(now);
    if scheduled > 0 {
        field(&mut out, "定时休眠伏笔数", &scheduled.to_string(), 1);
    }
    field(
        &mut out,
        "上次伏笔扫描轮次",
        &s.creative
            .last_setup_turn
            .map_or_else(|| "无".into(), |t| format!("第 {t} 轮")),
        1,
    );
    for &status in HookStatus::VARIANTS {
        let count = s
            .creative
            .hooks
            .iter()
            .filter(|h| h.status == status)
            .count();
        field(
            &mut out,
            translated(serde_json::to_value(status)?.as_str().unwrap_or("")),
            &count.to_string(),
            1,
        );
    }
    for h in s
        .creative
        .hooks
        .iter()
        .filter(|h| matches!(h.status, HookStatus::Established | HookStatus::Ready))
    {
        hook_line(&mut out, h, now)?;
    }
    write_comedy_summary(&mut out, s);
    write_environment_summary(&mut out, s);
    write_wish_summary(&mut out, s);
    out.push('\n');
    out.push_str(&draw(s, turn, false));
    Ok(out)
}

fn write_comedy_summary(out: &mut String, s: &DramaState) {
    out.push_str("\n反应式吐槽与连续回\n");
    if let Some(beat) = &s.creative.selected_comedy_beat {
        let kind_label = match &beat.kind {
            nekos::components::planning::drama::events::StandaloneComedyKind::Reactive => {
                match beat.opening.mode {
                    ComedyBeatMode::Closing => "反应式吐槽 · 收束包袱",
                    ComedyBeatMode::Volley => "反应式吐槽 · 传球加码",
                }
            }
            nekos::components::planning::drama::events::StandaloneComedyKind::Escalation {
                ..
            } => {
                if beat.is_closing() {
                    "连续回收束拍"
                } else {
                    "连续回加码拍"
                }
            }
        };
        field(
            out,
            "本轮待展开包袱",
            &format!("{} ({kind_label})", beat.id),
            1,
        );
        field(out, "蓄势铺垫", &beat.opening.buildup, 2);
        field(out, "核心爆点", &beat.opening.punch, 2);
        if let Some(aftershock) = beat.opening.aftershock.as_deref() {
            field(out, "爆点反响", aftershock, 2);
        }
        if let Some(unresolved) = beat.opening.unresolved.as_deref() {
            field(out, "待回应事项", unresolved, 2);
        }
    } else {
        field(out, "本轮待展开包袱", "无", 1);
    }
    if let Some(gag) = &s.creative.running_gag {
        field(
            out,
            "活跃连续笑点",
            &format!(
                "{} · {:?} · {:?} · 已演 {} 拍",
                gag.id, gag.origin, gag.status, gag.current_beat
            ),
            1,
        );
        field(out, "核心前提", &gag.premise, 2);
        field(out, "参与人物", &gag.actors.join("、"), 2);
        if !gag.prior_beats.is_empty() {
            tree(out, "历拍摘要", &json!(gag.prior_beats), 2);
        }
    } else {
        field(out, "活跃连续笑点", "无", 1);
    }
    for gag in s.creative.ended_running_gags.iter().rev().take(3) {
        let status_label = match gag.status {
            nekos::components::planning::drama::events::RunningGagStatus::Resolved => "已收束",
            nekos::components::planning::drama::events::RunningGagStatus::Dropped => "已放弃",
            _ => "已结束",
        };
        field(
            out,
            "已结束连续笑点",
            &format!(
                "{} · {status_label}（{}）",
                gag.id,
                gag.end_reason.as_deref().map_or("无原因", translated)
            ),
            1,
        );
    }
}

fn environment_trigger_label(kind: EnvironmentTriggerKind) -> &'static str {
    match kind {
        EnvironmentTriggerKind::Entry => "入场定调",
        EnvironmentTriggerKind::MidScene => "中途推进",
        EnvironmentTriggerKind::None => "无",
    }
}

fn environment_tier_label(tier: EnvironmentTier) -> &'static str {
    match tier {
        EnvironmentTier::Everyday => "日常分化",
        EnvironmentTier::Offbeat => "罕见反常",
    }
}

fn write_environment_summary(out: &mut String, s: &DramaState) {
    out.push_str("\n外生环境多样性\n");
    field(
        out,
        "环境压力",
        &format!("{:.2}", s.creative.environment_pressure),
        1,
    );
    field(
        out,
        "环境冷却剩余",
        &format!("{} 轮", s.creative.environment_cooldown_remaining),
        1,
    );
    if let Some(env) = &s.creative.selected_environment {
        field(
            out,
            "本轮待展开环境",
            &format!(
                "{} ({} · {})",
                env.id,
                environment_trigger_label(env.trigger_kind),
                environment_tier_label(env.departure_tier)
            ),
            1,
        );
        field(out, "现场实况", &env.condition, 2);
        field(out, "感官锚点", &env.sensory_details.join("；"), 2);
    } else {
        field(out, "本轮待展开环境", "无", 1);
    }
    if let Some(pending) = &s.creative.pending_environment_review {
        field(
            out,
            "待核验环境",
            &format!(
                "{} (第 {} 轮 · {} · {})",
                pending.id,
                pending.turn,
                environment_trigger_label(pending.trigger_kind),
                environment_tier_label(pending.departure_tier)
            ),
            1,
        );
        field(out, "现场实况", &pending.condition, 2);
    } else {
        field(out, "待核验环境", "无", 1);
    }
    if s.creative.recent_realized_environments.is_empty() {
        field(out, "近期已落地环境", "无", 1);
    } else {
        for item in s.creative.recent_realized_environments.iter().rev() {
            field(
                out,
                "近期已落地环境",
                &format!(
                    "第 {} 轮 · {} · {} · {}",
                    item.turn,
                    environment_trigger_label(item.trigger_kind),
                    environment_tier_label(item.departure_tier),
                    item.condition
                ),
                1,
            );
        }
    }
}

fn wish_status_label(status: WishStatus) -> &'static str {
    match status {
        WishStatus::Dormant => "休眠",
        WishStatus::Surfaced => "已浮现",
        WishStatus::Realized => "已兑现",
        WishStatus::Expired => "已过期",
    }
}

fn wish_mode_label(mode: WishSurfaceMode) -> &'static str {
    match mode {
        WishSurfaceMode::ActNow => "立即实行",
        WishSurfaceMode::MentionAhead => "顺势提及",
    }
}

fn write_wish_summary(out: &mut String, s: &DramaState) {
    out.push_str("\n待机人物愿望\n");
    field(
        out,
        "愿望压力",
        &format!("{:.2}", s.creative.wish_pressure),
        1,
    );
    field(
        out,
        "愿望浮现冷却剩余",
        &format!("{} 轮", s.creative.wish_cooldown_remaining),
        1,
    );
    field(
        out,
        "上次愿望生成轮次",
        &s.creative
            .last_wish_generation_turn
            .map_or_else(|| "无".into(), |t| format!("第 {t} 轮")),
        1,
    );
    if let Some(sel) = &s.creative.selected_wish {
        if let Some(w) = s.creative.wishes.iter().find(|w| w.id == sel.wish_id) {
            field(
                out,
                "本轮待展开愿望",
                &format!(
                    "{} ({} · {} -> {})",
                    w.id,
                    wish_mode_label(sel.surface_mode),
                    w.owner,
                    w.preferred_partner.as_deref().unwrap_or("独自")
                ),
                1,
            );
            field(out, "愿望内容", &w.wish, 2);
        } else {
            field(out, "本轮待展开愿望", &sel.wish_id, 1);
        }
    } else {
        field(out, "本轮待展开愿望", "无", 1);
    }
    let active: Vec<_> = s
        .creative
        .wishes
        .iter()
        .filter(|w| matches!(w.status, WishStatus::Dormant | WishStatus::Surfaced))
        .collect();
    if active.is_empty() {
        field(out, "愿望蓄水池", "无", 1);
    } else {
        for w in active {
            field(
                out,
                &w.id,
                &format!(
                    "{} · {} (侧面 {}) -> {} · 生成第 {} 轮 · 未采纳 {} 次",
                    wish_status_label(w.status),
                    w.owner,
                    w.facet_id,
                    w.preferred_partner.as_deref().unwrap_or("独自"),
                    w.origin_turn,
                    w.unperformed_attempts
                ),
                1,
            );
            field(out, "愿望内容", &w.wish, 2);
        }
    }
    let archived: Vec<_> = s
        .creative
        .wishes
        .iter()
        .rev()
        .filter(|w| matches!(w.status, WishStatus::Realized | WishStatus::Expired))
        .take(5)
        .collect();
    if archived.is_empty() {
        field(out, "近期归档愿望", "无", 1);
    } else {
        for w in archived {
            field(
                out,
                &w.id,
                &format!(
                    "{} · {} -> {} · {}",
                    wish_status_label(w.status),
                    w.owner,
                    w.preferred_partner.as_deref().unwrap_or("独自"),
                    w.wish
                ),
                1,
            );
            if let Some(reason) = &w.closed_reason {
                field(out, "归档原因", reason, 2);
            }
        }
    }
}

fn draw_result_label(trace: &Value) -> String {
    if let Some(skip) = trace.get("skip").and_then(Value::as_str) {
        format!("跳过常规抽选（{}）", translated(skip))
    } else if trace
        .get("realizations")
        .and_then(Value::as_array)
        .is_some_and(|v| !v.is_empty())
    {
        "已选中表现".into()
    } else if let (Some(roll), Some(probability)) =
        (trace["roll"].as_f64(), trace["probability"].as_f64())
    {
        if roll >= probability {
            "概率未触发".into()
        } else {
            "已触发；最终选择未记录".into()
        }
    } else {
        "未记录".into()
    }
}

fn draw(s: &DramaState, turn: usize, full: bool) -> String {
    let Some(trace) = &s.last_trace else {
        return "最近一次抽选：暂无抽选记录\n".into();
    };
    let mut out = match trace.get("turn").and_then(Value::as_u64) {
        Some(n) => format!(
            "Drama draw · 第 {n} 轮 · 已提交{}\n",
            if n < turn as u64 {
                format!("（当前已提交第 {turn} 轮）")
            } else {
                String::new()
            }
        ),
        None => "Drama draw · 轮次未记录 · 已提交\n".into(),
    };
    field(&mut out, "结果", &draw_result_label(trace), 1);
    for key in [
        "pressure_before",
        "pressure_after",
        "cooldown_before",
        "cooldown_after",
        "probability",
        "roll",
        "activity_coupling",
    ] {
        tree(&mut out, key, &trace[key], 1);
    }
    if full {
        // Always expose missing core sections explicitly, then retain every extra
        // recorded section (including new trace fields introduced in the future).
        for key in ["casting", "filtered_eligibility", "realizations"] {
            tree(&mut out, key, &trace[key], 1);
        }
        if let Some(map) = trace.as_object() {
            for (key, value) in map {
                if !matches!(
                    key.as_str(),
                    "turn"
                        | "pressure_before"
                        | "pressure_after"
                        | "cooldown_before"
                        | "cooldown_after"
                        | "probability"
                        | "roll"
                        | "activity_coupling"
                        | "casting"
                        | "filtered_eligibility"
                        | "realizations"
                ) {
                    tree(&mut out, key, value, 1);
                }
            }
        }
    }
    out
}

fn history(s: &DramaState) -> Result<String> {
    let mut out = "已退出方向\n".to_owned();
    let mut ended: Vec<_> = s.ended.iter().collect();
    ended.sort_by_key(|r| std::cmp::Reverse(r.turn));
    if ended.is_empty() {
        field(&mut out, "历史", "无", 1);
    }
    for r in ended {
        tree(&mut out, &r.direction.core.id, &serde_json::to_value(r)?, 1);
    }
    Ok(out)
}

fn detail(s: &DramaState, id: &str) -> Result<String> {
    let value = if let Some(d) = s.directions().find(|d| d.core.id == id) {
        Some(serde_json::to_value(d)?)
    } else if let Some(r) = s.ended.iter().find(|r| r.direction.core.id == id) {
        Some(serde_json::to_value(r)?)
    } else if let Some(h) = s.creative.hooks.iter().find(|h| h.id == id) {
        Some(serde_json::to_value(h)?)
    } else if let Some(g) = s.creative.running_gag.as_ref().filter(|g| g.id == id) {
        Some(serde_json::to_value(g)?)
    } else if let Some(g) = s.creative.ended_running_gags.iter().find(|g| g.id == id) {
        Some(serde_json::to_value(g)?)
    } else if let Some(e) = s
        .creative
        .selected_environment
        .as_ref()
        .filter(|e| e.id == id)
    {
        Some(serde_json::to_value(e)?)
    } else if let Some(p) = s
        .creative
        .pending_environment_review
        .as_ref()
        .filter(|p| p.id == id)
    {
        Some(serde_json::to_value(p)?)
    } else if let Some(w) = s.creative.wishes.iter().find(|w| w.id == id) {
        Some(serde_json::to_value(w)?)
    } else {
        None
    };
    let Some(value) = value else {
        return Ok(format!("未找到 Drama 命令或 ID：{id}\n{USAGE}"));
    };
    let mut out = String::new();
    tree(&mut out, id, &value, 0);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::repl::command::DramaAction;
    use nekos::components::planning::drama::ExitKind;
    use nekos::components::planning::drama::RetiredDirection;

    fn fixture() -> DramaState {
        let direction: Direction = serde_json::from_value(json!({
            "direction": {
                "id":"d23", "created_turn":23, "created_at":"2026-10-19T10:35:00Z",
                "status":"active", "reason":"测试方向",
                "selections":[{
                    "actor":"巧克力",
                    "facet":{"id":"attention", "characters":["巧克力"], "description":"争取关注",
                        "impact":"single_or_multi_beat"},
                    "realization":{"scale":"multi_beat", "required":true, "relation":"interaction",
                        "counterpart":"嘉祥", "player_dependent":true},
                    "characterization":{"id":"c1", "characterization":"主动展示刚完成的工作"}
                }],
                "evidence":[{"actor":"巧克力", "facet_id":"attention", "realized":true, "turn":24}]
            }, "opening":null
        }))
        .unwrap();
        let mut s = DramaState::default();
        s.directions.push(direction);
        s.creative.last_setup_turn = Some(24);
        s.creative.hooks.push(
            serde_json::from_value(json!({
                "id":"h08", "status":"established", "evidence":[],
                "ready_since":null, "payoff_backoff_until_turn":null, "payoff_miss_count":0,
                "created_turn":24, "created_at":"2026-10-19T10:40:00Z",
                "proposal":{"detail":"留在桌上的便签", "existing_evidence":null, "earliest_time":null}
            }))
            .unwrap(),
        );
        s.last_trace = Some(
            json!({"turn":24, "pressure_before":2.0, "pressure_after":0.0,
                "cooldown_before":0, "cooldown_after":2, "probability":0.8, "roll":0.2,
                "realizations":s.directions[0].core.selections,
                "casting":{"draws":[{"actors":["巧克力"], "actor_weights":[1000], "actor_roll":42}]},
                "filtered_eligibility":[{"actor":"香草", "exclusions":["quiet"]}]
            }),
        );
        s
    }

    #[test]
    fn summary_separates_plans_and_hooks_without_dumping_configuration() {
        let s = fixture();
        let text = format(Some(&s), 24, None).unwrap();
        for expected in [
            "已提交 24 轮",
            "当前创作方向（1）",
            "d23：进行中 · 已提交 2 轮",
            "巧克力 / attention",
            "争取关注",
            "主动展示刚完成的工作",
            "第 24 轮",
            "活跃伏笔数：1",
            "上次伏笔扫描轮次：第 24 轮",
            "h08：已成立 · 第 24 轮（2026-10-19T10:40:00Z）",
            "留在桌上的便签",
        ] {
            assert!(text.contains(expected), "missing {expected}: {text}");
        }
        for hidden in [
            "profiles",
            "人物权重",
            "筛选后资格",
            "established_interaction",
            "实际事件",
        ] {
            assert!(!text.contains(hidden), "summary exposed {hidden}");
        }
    }

    #[test]
    fn draw_uses_saved_turn_and_explains_success_failure_and_missing_data() {
        let mut s = fixture();
        let text = format(Some(&s), 25, Some(&DramaAction::Draw)).unwrap();
        for expected in [
            "第 24 轮 · 已提交",
            "当前已提交第 25 轮",
            "已选中表现",
            "人物权重",
            "1000",
            "人物骰点",
            "排除项：quiet",
            "最终选中表现",
        ] {
            assert!(text.contains(expected), "missing {expected}: {text}");
        }
        s.last_trace = Some(json!({"turn":25, "skip":"cooldown"}));
        let text = format(Some(&s), 25, Some(&DramaAction::Draw)).unwrap();
        assert!(text.contains("第 25 轮 · 已提交"));
        assert!(text.contains("跳过常规抽选（冷却中）"));
        assert!(text.contains("压力（之前）：未记录"));
        assert!(!text.contains("已选中表现"));
        s.last_trace = Some(json!({"turn":25, "roll":0.9, "probability":0.2}));
        assert!(draw(&s, 25, true).contains("概率未触发"));
        s.last_trace = Some(json!({"casting":{}}));
        let text = draw(&s, 25, true);
        assert!(text.contains("轮次未记录"));
        assert!(text.contains("结果：未记录"));
        s.last_trace = None;
        assert!(draw(&s, 25, true).contains("暂无抽选记录"));
    }

    #[test]
    fn history_is_reverse_chronological_and_ids_resolve_all_record_types() {
        let mut s = fixture();
        for (id, turn) in [("old", 20), ("recent", 23)] {
            let mut d = s.directions[0].clone();
            d.core.id = id.into();
            s.ended.push(RetiredDirection {
                direction: d,
                exit: ExitKind::Completed,
                turn,
                reason: "表现已完成".into(),
            });
        }
        let text = history(&s).unwrap();
        assert!(text.find("recent").unwrap() < text.find("old").unwrap());
        assert!(text.contains("证据"));
        assert!(text.contains("退出类型：完成"));
        for (id, expected) in [
            ("d23", "表现规模限制"),
            ("recent", "表现已完成"),
            ("h08", "留在桌上的便签"),
        ] {
            assert!(detail(&s, id).unwrap().contains(expected));
        }
        assert!(detail(&s, "d2").unwrap().contains(USAGE));
        assert!(detail(&s, "draw extra").unwrap().contains(USAGE));
    }

    #[test]
    fn json_keeps_original_structure_and_unrealized_calculation() {
        let mut s = fixture();
        let value: Value =
            serde_json::from_str(&format(Some(&s), 24, Some(&DramaAction::Json)).unwrap()).unwrap();
        assert_eq!(value["drama"], serde_json::to_value(&s).unwrap());
        assert_eq!(
            value["direction_debug"],
            json!([{"id":"d23", "committed_rounds":2, "unrealized":[]}])
        );
        s.directions[0].core.evidence.clear();
        let value: Value =
            serde_json::from_str(&format(Some(&s), 24, Some(&DramaAction::Json)).unwrap()).unwrap();
        assert_eq!(
            value["direction_debug"][0]["unrealized"],
            json!(s.directions[0].core.selections)
        );
    }

    #[test]
    fn disabled_and_empty_states_and_long_text_are_readable() {
        for view in [
            None,
            Some(DramaAction::Draw),
            Some(DramaAction::History),
            Some(DramaAction::Json),
            Some(DramaAction::Show("unknown".into())),
        ] {
            assert_eq!(format(None, 0, view.as_ref()).unwrap(), "Drama 未启用");
        }
        let s = DramaState::default();
        assert!(format(Some(&s), 0, None).unwrap().contains("方向：无"));
        assert!(history(&s).unwrap().contains("历史：无"));
        let mut out = String::new();
        field(&mut out, "说明", &"长内容".repeat(80), 1);
        assert!(out.lines().count() > 2);
        assert!(out.lines().skip(1).all(|line| line.starts_with("    ")));
    }

    #[test]
    fn invalidated_hook_renders_chinese_in_summary_and_detail() {
        let mut s = fixture();
        s.creative.hooks.push(
            serde_json::from_value(json!({
                "id":"h09", "status":"invalidated", "evidence":[],
                "ready_since":null, "payoff_backoff_until_turn":null, "payoff_miss_count":0,
                "created_turn":18, "created_at":"2026-10-19T09:00:00Z",
                "proposal":{"detail":"十二点前叫醒午睡的香草", "existing_evidence":null, "earliest_time":null}
            }))
            .unwrap(),
        );
        let text = format(Some(&s), 24, None).unwrap();
        assert!(text.contains("活跃伏笔数：1"), "{text}");
        assert!(text.contains("已失效：1"), "{text}");
        assert!(!text.contains("h09：已失效"), "{text}");
        let shown = detail(&s, "h09").unwrap();
        assert!(shown.contains("状态：已失效"), "{shown}");
        assert!(shown.contains("创建时间：2026-10-19T09:00:00Z"), "{shown}");
        assert!(shown.contains("十二点前叫醒午睡的香草"), "{shown}");
    }

    #[test]
    fn wish_summary_and_detail_render_in_chinese() {
        use nekos::components::planning::drama::events::{
            CharacterWish, SelectedWish, WishStatus, WishSurfaceMode,
        };
        let mut s = DramaState::default();
        s.creative.wish_pressure = 4.5;
        s.creative.wish_cooldown_remaining = 1;
        s.creative.last_wish_generation_turn = Some(3);
        s.creative.wishes.push(CharacterWish {
            id: "wish_3_1".into(),
            owner: "桂".into(),
            facet_id: "cinnamon_1".into(),
            preferred_partner: Some("巧克力".into()),
            wish: "想拉巧克力玩蒙眼猜味小游戏".into(),
            origin_turn: 3,
            status: WishStatus::Surfaced,
            surfaced_turn: Some(4),
            unperformed_attempts: 0,
            closed_reason: None,
        });
        s.creative.selected_wish = Some(SelectedWish {
            wish_id: "wish_3_1".into(),
            surface_mode: WishSurfaceMode::ActNow,
        });
        let text = format(Some(&s), 4, None).unwrap();
        assert!(text.contains("待机人物愿望"), "{text}");
        assert!(text.contains("愿望压力：4.50"), "{text}");
        assert!(text.contains("立即实行"), "{text}");
        assert!(text.contains("想拉巧克力玩蒙眼猜味小游戏"), "{text}");
        let shown = detail(&s, "wish_3_1").unwrap();
        assert!(shown.contains("发起人物：桂"), "{shown}");
        assert!(shown.contains("状态：已浮现"), "{shown}");
    }

    #[test]
    fn reactive_comedy_foreground_filter_skips_render_in_chinese() {
        for (skip, expected) in [
            ("required_actor_offscreen", "必须回应对象已离屏"),
            ("scene_transition", "本轮发生转场或跳时"),
        ] {
            let mut s = DramaState::default();
            s.last_trace = Some(serde_json::json!({
                "turn": 338,
                "reactive_comedy": {
                    "turn_tone": { "tone_category": "riffable" },
                    "probability": 1.0,
                    "triggered": false,
                    "skip": skip
                }
            }));
            let shown = format(Some(&s), 338, Some(&DramaAction::Draw)).unwrap();
            assert!(shown.contains(expected), "{shown}");
        }
    }
}

/// High-signal Chinese summary for `:debug attempt` `drama_draw` local diagnostics.
/// Supports both `Option<DramaState>` snapshots emitted by the planner and direct trace objects.
/// Returns `None` if the JSON does not match a recognized shape so callers can fall back to JSON.
pub(super) fn draw_attempt_summary(raw: &Value) -> Option<String> {
    const DRAW_KEYS: &[&str] = &[
        "turn",
        "skip",
        "pressure_before",
        "pressure_after",
        "cooldown_before",
        "cooldown_after",
        "increment",
        "probability",
        "roll",
        "activity_coupling",
        "turn_tone",
        "casting",
        "reactive_comedy",
        "environment",
        "wish",
        "facet_comedy",
        "characterizations",
        "counterpart_selection",
        "counterpart_weights",
        "realizations",
    ];
    if raw.is_null() {
        return Some("Drama 未启用（无抽签记录）\n".into());
    }
    let obj = raw.as_object()?;
    let trace = if let Some(last_trace) = obj.get("last_trace") {
        if last_trace.is_null() {
            let mut out = String::new();
            let detail = match (
                obj.get("pressure").and_then(Value::as_f64),
                obj.get("cooldown_remaining").and_then(Value::as_u64),
            ) {
                (Some(pressure), Some(cooldown)) => {
                    format!("暂无本轮抽签轨迹（当前压力={pressure:.2}，冷却剩余={cooldown} 轮）")
                }
                _ => "暂无本轮抽签轨迹".into(),
            };
            field(&mut out, "结果", &detail, 0);
            return Some(out);
        }
        if !last_trace.is_object() {
            return None;
        }
        last_trace
    } else {
        if !DRAW_KEYS.iter().any(|key| obj.contains_key(*key)) {
            return None;
        }
        raw
    };

    let mut out = String::new();
    if let Some(turn) = trace.get("turn").and_then(Value::as_u64) {
        field(&mut out, "轮次", &format!("第 {turn} 轮"), 0);
    }
    if trace.get("skip").is_some()
        || trace.get("realizations").is_some()
        || trace.get("roll").is_some()
        || trace.get("probability").is_some()
    {
        field(&mut out, "结果", &draw_result_label(trace), 0);
    }
    for key in [
        "skip",
        "pressure_before",
        "increment",
        "pressure_after",
        "cooldown_before",
        "cooldown_after",
        "probability",
        "roll",
        "activity_coupling",
        "turn_tone",
    ] {
        if let Some(val) = trace.get(key)
            && !val.is_null()
        {
            tree(&mut out, key, val, 0);
        }
    }
    for key in [
        "casting",
        "counterpart_selection",
        "counterpart_weights",
        "characterizations",
        "facet_comedy",
        "reactive_comedy",
        "environment",
        "wish",
        "realizations",
    ] {
        if let Some(val) = trace.get(key)
            && !val.is_null()
        {
            if matches!(key, "counterpart_weights" | "realizations")
                && val.as_array().is_some_and(Vec::is_empty)
            {
                continue;
            }
            tree(&mut out, key, val, 0);
        }
    }
    (!out.is_empty()).then_some(out)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct WishSeedDiagnostic {
    seed: String,
    owners: Vec<String>,
    owner_weights: Vec<u64>,
    owner_roll: u64,
    owner: String,
    facets: Vec<String>,
    facet_weights: Vec<u64>,
    facet_roll: u64,
    facet_id: String,
    partners: Vec<Option<String>>,
    partner_weights: Vec<u64>,
    partner_roll: u64,
    preferred_partner: Option<String>,
}

fn format_weighted_pool<'a>(items: impl Iterator<Item = &'a str>, weights: &[u64]) -> String {
    let items: Vec<&str> = items.collect();
    if items.is_empty() {
        return "无".into();
    }
    if items.len() == weights.len() {
        items
            .into_iter()
            .zip(weights)
            .map(|(name, w)| format!("{name}({w})"))
            .collect::<Vec<_>>()
            .join("、")
    } else {
        let weights_text = weights
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("、");
        format!("{}（权重：{weights_text}）", items.join("、"))
    }
}

/// High-signal Chinese summary for `:debug attempt` `drama_wish_seed` local diagnostics.
pub(super) fn wish_seed_summary(raw: &str) -> Option<String> {
    let trace: WishSeedDiagnostic = serde_json::from_str(raw).ok()?;
    let partner = trace.preferred_partner.as_deref().unwrap_or("独自");
    let mut out = String::new();
    field(
        &mut out,
        "抽签结果",
        &format!(
            "归属角色={} · 切面={} · 偏置对象={partner}",
            trace.owner, trace.facet_id
        ),
        0,
    );
    field(&mut out, "抽签种子", &trace.seed, 0);
    let owners_pool = format_weighted_pool(
        trace.owners.iter().map(String::as_str),
        &trace.owner_weights,
    );
    field(
        &mut out,
        "归属角色候选池",
        &format!("{owners_pool}（骰点={} -> {}）", trace.owner_roll, trace.owner),
        0,
    );
    let facets_pool = format_weighted_pool(
        trace.facets.iter().map(String::as_str),
        &trace.facet_weights,
    );
    field(
        &mut out,
        "切面候选池",
        &format!(
            "{facets_pool}（骰点={} -> {}）",
            trace.facet_roll, trace.facet_id
        ),
        0,
    );
    let partners_pool = format_weighted_pool(
        trace
            .partners
            .iter()
            .map(|p| p.as_deref().unwrap_or("独自")),
        &trace.partner_weights,
    );
    field(
        &mut out,
        "偏置对象候选池",
        &format!("{partners_pool}（骰点={} -> {partner}）", trace.partner_roll),
        0,
    );
    Some(out)
}
