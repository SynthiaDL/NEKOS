use std::fmt::Write as _;

use crate::runtime_types::{ContextDraft, SimulatorResult};

pub fn simulator_input(context: &ContextDraft, user_input: &str) -> String {
    let mut output = String::new();
    output.push_str("## 主控人物\n\n");
    output.push_str(&context.session.player_character);
    output.push_str("\n\n## 人物设定\n\n");
    output.push_str(or_none(&context.character_canon));
    output.push_str("\n\n## 场景前情\n\n");
    output.push_str(or_none(&context.scene_context));
    output.push_str("\n\n## 对话记录\n");
    if context.transcript.is_empty() {
        output.push_str("\n（无）\n");
    } else {
        for entry in &context.transcript {
            let _ = write!(
                output,
                "\n### 时间：{}\n\n用户：\n{}\n\n模拟器：\n{}\n",
                entry.turn.end_time, entry.turn.user_input, entry.narrative
            );
        }
    }
    let _ = write!(
        output,
        "\n## 当前时间\n\n{}\n\n## 本轮用户输入\n\n{user_input}",
        context.current_time
    );
    output
}

pub fn renderer_input(
    simulated: &SimulatorResult,
    style: &str,
    character_canon: &str,
    player_character: &str,
) -> String {
    let result = serde_json::to_string_pretty(simulated).expect("simulator result is serializable");
    format!(
        "## 主控人物\n\n{player_character}\n\n## 风格要求\n\n{style}\n\n## 人物设定\n\n{}\n\n## Simulator 输出\n\n```json\n{result}\n```",
        or_none(character_canon)
    )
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
    use crate::runtime_types::{
        ArchivedTurn, ContextDraft, Session, SimulatorResult, TranscriptTurn,
    };

    use super::{renderer_input, simulator_input};

    #[test]
    fn invariant_simulator_receives_timestamped_transcript_and_player_character() {
        let context = ContextDraft {
            session: Session {
                id: "session".into(),
                player_character: "嘉祥".into(),
                scene_id: None,
                parent_session_id: None,
                parent_session_last_turn_id: None,
                last_turn_id: Some("turn-1".into()),
            },
            current_time: "2026-09-03T12:01:00+09:00".into(),
            scene_context: "### 时间：2026-09-03T12:00:00+09:00\n\n世界：店内很安静。".into(),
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
        };
        let input = simulator_input(&context, "嘉祥：午饭吃什么？");
        assert!(input.starts_with("## 主控人物\n\n嘉祥\n"));
        assert!(input.contains("### 时间：2026-09-03T12:01:00+09:00"));
        assert!(input.contains("用户：\n嘉祥：我回来了。"));
        assert!(input.contains("模拟器：\n巧克力：主人，欢迎回来！"));
        assert!(input.ends_with("## 本轮用户输入\n\n嘉祥：午饭吃什么？"));
    }

    #[test]
    fn invariant_renderer_receives_character_canon_with_simulator_output() {
        let simulated = SimulatorResult {
            elapsed_minutes: 1,
            narrative: "巧克力：主人，欢迎回来！".into(),
            options: Vec::new(),
        };
        let input = renderer_input(&simulated, "温暖活泼", "巧克力很活泼。", "嘉祥");
        assert!(input.starts_with("## 主控人物\n\n嘉祥\n"));
        assert!(input.contains("## 人物设定\n\n巧克力很活泼。"));
        assert!(input.contains("## Simulator 输出"));
    }
}
