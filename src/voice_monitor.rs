//! Runtime frequency control for Vanilla's technical register, based on committed speech.
use rand::{Rng, SeedableRng, rngs::StdRng};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Error, Result, runtime_types::ContextDraft};

pub const INSTRUCTIONS: &str = "\n\n## Runtime 声线频率识别（只识别，不自行裁决频率）\n请在 voice_style 返回 history 与 candidate 的识别结果。history 对上述每个已提交 (turn, utterance) 发言块恰好返回一次，candidate 对当前候选返回一次。Runtime 声线识别数据是独立的发言窗口，不受人格审校的最近轮次滑窗或 authoritative canonical turn ids 范围限制；其中较早的发言也必须逐项识别。这些额外发言只用于 voice_style 分类，不扩大其他人格审校的历史范围。以本次 Runtime 数据为准，不沿用上一请求的识别列表。仅识别香草本人说出口的技术腔：把日常感受、愿望或回应写成参数测量、公式关系、系统/机能运行或技术检测报告式表达。不是看关键词；普通的冷热、数量、时间描述，真实工作所需的技术说明，或单说“失误”“更正”不自动算技术腔。角色动作、旁白分析和其他人的话不计。technical=true 时 evidence 必须逐字引用所给发言中的代表性原句；false 时 evidence 为空。只报告是否出现，不计算次数或概率，不因为过去出现过或本轮出现技术腔就在 requires_revision/review 中要求修复；runtime 独立决定该风格是否拒绝。其他身份、关系、称呼与人格问题照常审查。没有此识别任务时 voice_style 返回 null。";

pub const INPUT_MARKER: &str = "\n\nRuntime 声线识别数据：\n";

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub enabled: bool,
    pub window: usize,
    pub rejection_step: f64,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            window: 8,
            rejection_step: 0.25,
        }
    }
}
impl Config {
    pub fn validate(&self) -> Result<()> {
        if self.window == 0
            || self.window > 100
            || !self.rejection_step.is_finite()
            || self.rejection_step <= 0.0
            || self.rejection_step > 1.0
        {
            return Err(Error::InvalidPromptConfig(
                "voice_monitor requires window 1..100 and rejection_step (0,1]".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Detection {
    pub technical: bool,
    /// Exact quotation from the character's spoken words; empty when absent.
    pub evidence: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HistoricalDetection {
    pub turn: u64,
    pub utterance: usize,
    pub detection: Detection,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Assessment {
    pub history: Vec<HistoricalDetection>,
    pub candidate: Detection,
}
#[derive(Debug, Clone, Serialize)]
pub struct Speech {
    pub turn: u64,
    pub utterance: usize,
    pub text: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct Window {
    pub history: Vec<Speech>,
    pub candidate: String,
}
#[derive(Debug, Serialize)]
pub struct Decision {
    pub actor: &'static str,
    pub style: &'static str,
    pub assessment: Assessment,
    pub previous_occurrences: usize,
    pub probability: f64,
    pub roll: f64,
    /// This beat's gate also applies during revisions; never rerolled.
    pub disallowed: bool,
    pub requires_revision: bool,
}

/// Only actual dialogue, excluding *action* blocks, narration and other characters.
pub fn speech(narrative: &str) -> String {
    speech_blocks(narrative).join("\n")
}

fn speech_blocks(narrative: &str) -> Vec<String> {
    let mut result = Vec::new();
    for line in narrative.lines() {
        if let Some(text) = line
            .trim()
            .strip_prefix("香草：")
            .or_else(|| line.trim().strip_prefix("香草:"))
        {
            let mut action = false;
            let spoken: String = text
                .chars()
                .filter(|c| {
                    if *c == '*' {
                        action = !action;
                        false
                    } else {
                        !action
                    }
                })
                .collect();
            if !spoken.trim().is_empty() {
                result.push(spoken.trim().to_owned());
            }
        }
    }
    result
}

impl Window {
    pub fn new(context: &ContextDraft, candidate: &str, config: &Config) -> Option<Self> {
        if !config.enabled || context.session.player_character == "香草" {
            return None;
        }
        let candidate = speech(candidate);
        if candidate.is_empty() {
            return None;
        }
        let mut history = Vec::new();
        for t in context.transcript.iter().rev() {
            for (index, text) in speech_blocks(&t.narrative).into_iter().enumerate().rev() {
                history.push(Speech {
                    turn: t.turn.turn_sequence,
                    utterance: index + 1,
                    text,
                });
                if history.len() == config.window {
                    break;
                }
            }
            if history.len() == config.window {
                break;
            }
        }
        history.reverse();
        Some(Self { history, candidate })
    }

    pub fn input(&self) -> Result<String> {
        Ok(format!("{INPUT_MARKER}{}", serde_json::to_string(self)?))
    }

    pub fn decide(
        &self,
        assessment: Assessment,
        config: &Config,
        boundary: &str,
    ) -> Result<Decision> {
        let invalid =
            |detail: String| Error::InvalidModelOutput(format!("voice monitor: {detail}"));
        let expected: std::collections::BTreeSet<_> =
            self.history.iter().map(|s| (s.turn, s.utterance)).collect();
        let mut identifiers = std::collections::BTreeSet::new();
        for row in &assessment.history {
            let key = (row.turn, row.utterance);
            let Some(source) = self
                .history
                .iter()
                .find(|s| s.turn == row.turn && s.utterance == row.utterance)
            else {
                return Err(invalid(format!("unexpected history entry {key:?}")));
            };
            if !identifiers.insert(key) {
                return Err(invalid(format!("duplicate history entry {key:?}")));
            }
            if !valid_detection(&row.detection, &source.text) {
                return Err(invalid(format!(
                    "invalid speech evidence for history entry {key:?}"
                )));
            }
        }
        let missing: Vec<_> = expected.difference(&identifiers).copied().collect();
        if !missing.is_empty() {
            return Err(invalid(format!(
                "incomplete history: expected {} entries, received {}; missing {missing:?}",
                self.history.len(),
                assessment.history.len()
            )));
        }
        if !valid_detection(&assessment.candidate, &self.candidate) {
            return Err(invalid("invalid speech evidence for candidate".into()));
        }
        let previous_occurrences = assessment
            .history
            .iter()
            .filter(|d| d.detection.technical)
            .count();
        let probability = (f64::from(previous_occurrences as u32) * config.rejection_step).min(1.0);
        let seed: [u8; 32] = Sha256::digest(format!("voice-v1:{boundary}:香草:technical")).into();
        let roll = StdRng::from_seed(seed).random::<f64>();
        let disallowed = roll < probability;
        Ok(Decision {
            actor: "香草",
            style: "technical",
            requires_revision: disallowed && assessment.candidate.technical,
            assessment,
            previous_occurrences,
            probability,
            roll,
            disallowed,
        })
    }
}

fn valid_detection(detection: &Detection, source: &str) -> bool {
    if detection.technical {
        !detection.evidence.trim().is_empty() && source.contains(&detection.evidence)
    } else {
        detection.evidence.is_empty()
    }
}

impl Decision {
    pub fn repair(&self) -> String {
        format!(
            "runtime 本轮拒绝香草的技术腔发言（近期 {} 次，概率 {:.0}%）。当前证据：{}。只将她的技术报告/参数公式/机器运行式说法改为共同指南规定的朴素、简短的日常表达，保留已有感受、愿望、请求、有效回应、事实、动作、互动对象和局部结果；不新增笑点或换成人物招牌行为。此限制持续到本轮终稿，不重新抽签，也不借当前返修添加新的技术腔。",
            self.previous_occurrences,
            self.probability * 100.0,
            self.assessment.candidate.evidence
        )
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;
    use crate::runtime_types::{ArchivedTurn, Session, TranscriptTurn};

    fn context(rows: &[&str]) -> ContextDraft {
        ContextDraft {
            session: Session {
                id: "session".into(),
                player_character: "嘉祥".into(),
                scene_id: None,
                parent_session_id: None,
                parent_session_last_turn_id: None,
                last_turn_id: None,
                context_revision: 0,
            },
            current_time: String::new(),
            scene_context: String::new(),
            character_canon: String::new(),
            transcript: rows
                .iter()
                .enumerate()
                .map(|(i, narrative)| TranscriptTurn {
                    turn: ArchivedTurn {
                        id: i.to_string(),
                        session_id: "session".into(),
                        parent_turn_id: None,
                        request_id: i.to_string(),
                        turn_sequence: i as u64 + 1,
                        user_input: String::new(),
                        end_time: String::new(),
                    },
                    narrative: (*narrative).into(),
                })
                .collect(),
        }
    }
    fn detection(text: &str, technical: bool) -> Detection {
        Detection {
            technical,
            evidence: if technical {
                text.into()
            } else {
                String::new()
            },
        }
    }
    fn assessment(window: &Window, count: usize, candidate: bool) -> Assessment {
        Assessment {
            history: window
                .history
                .iter()
                .enumerate()
                .map(|(i, s)| HistoricalDetection {
                    turn: s.turn,
                    utterance: s.utterance,
                    detection: detection(&s.text, i < count),
                })
                .collect(),
            candidate: detection(&window.candidate, candidate),
        }
    }
    #[test]
    fn extracts_speech_and_counts_actual_blocks_across_silent_turns() {
        assert_eq!(
            speech(
                "旁白：机能。\n巧克力：公式。\n香草：*系统启动*暖和。\n香草:*点头*喜欢。\n香草：*摇头*"
            ),
            "暖和。\n喜欢。"
        );
        let c = context(&[
            "香草：旧的。",
            "香草：第一句。\n香草：第二句。",
            "巧克力：你好。",
            "香草：第三句。",
        ]);
        let config = Config {
            window: 3,
            ..Config::default()
        };
        let window = Window::new(&c, "香草：现在。", &config).unwrap();
        assert_eq!(
            window
                .history
                .iter()
                .map(|s| (s.turn, s.utterance, s.text.as_str()))
                .collect::<Vec<_>>(),
            vec![(2, 1, "第一句。"), (2, 2, "第二句。"), (4, 1, "第三句。")]
        );
        assert!(Window::new(&c, "香草：*点头*", &config).is_none());
        assert!(Window::new(&c, "巧克力：现在。", &config).is_none());
        assert!(
            Window::new(
                &c,
                "香草：现在。",
                &Config {
                    enabled: false,
                    ..config.clone()
                }
            )
            .is_none()
        );
        let mut player = c;
        player.session.player_character = "香草".into();
        assert!(Window::new(&player, "香草：现在。", &config).is_none());
    }
    #[test]
    fn probability_uses_only_prior_occurrences_caps_and_replays() {
        let config = Config::default();
        let c = context(&[
            "香草：一。",
            "香草：二。",
            "香草：三。",
            "香草：四。",
            "香草：五。",
        ]);
        let window = Window::new(&c, "香草：机能停止。", &config).unwrap();
        for count in 0..=5 {
            let a = assessment(&window, count, true);
            let decision = window.decide(a.clone(), &config, "boundary").unwrap();
            let replay = window.decide(a, &config, "boundary").unwrap();
            assert_eq!(decision.previous_occurrences, count);
            assert_eq!(
                decision.probability,
                (f64::from(count as u32) * 0.25).min(1.0)
            );
            assert_eq!(decision.roll, replay.roll);
            assert_eq!(decision.disallowed, replay.disallowed);
            if count == 0 {
                assert!(!decision.requires_revision);
            }
            if count >= 4 {
                assert!(decision.requires_revision);
            }
        }
        let natural = window
            .decide(assessment(&window, 5, false), &config, "boundary")
            .unwrap();
        assert!(natural.disallowed);
        assert!(!natural.requires_revision);
    }
    #[test]
    fn rejects_incomplete_duplicate_and_fabricated_evidence() {
        let config = Config::default();
        let window =
            Window::new(&context(&["香草：一。\n香草：二。"]), "香草：三。", &config).unwrap();
        let valid = assessment(&window, 2, true);
        assert!(window.decide(valid.clone(), &config, "b").is_ok());
        let mut missing = valid.clone();
        missing.history.pop();
        assert!(window.decide(missing, &config, "b").is_err());
        let mut duplicate = valid.clone();
        duplicate.history[1] = duplicate.history[0].clone();
        assert!(window.decide(duplicate, &config, "b").is_err());
        let mut fabricated = valid.clone();
        fabricated.candidate.evidence = "旁白的分析".into();
        assert!(window.decide(fabricated, &config, "b").is_err());
        let mut wrong_turn = valid.clone();
        wrong_turn.history[0].turn = 100;
        assert!(window.decide(wrong_turn, &config, "b").is_err());
        let mut inconsistent = valid;
        inconsistent.candidate.technical = false;
        assert!(window.decide(inconsistent, &config, "b").is_err());
    }
    #[test]
    fn reports_entries_omitted_by_turn_sliding_window() {
        let config = Config::default();
        let c = context(&[
            "香草：第一句。",
            "香草：第二句。",
            "香草：第三句。",
            "香草：第四句。",
            "香草：第五句。",
            "香草：第六句。",
            "香草：第七句。",
            "巧克力：你好。",
            "香草：第八句。",
            "巧克力：再见。",
        ]);
        let window = Window::new(&c, "香草：现在。", &config).unwrap();
        let complete = assessment(&window, 0, false);
        assert!(window.decide(complete.clone(), &config, "b").is_ok());
        let mut truncated = complete;
        // A five-turn audit window contains only three of the eight speech blocks.
        truncated.history.retain(|row| row.turn >= 6);
        let error = window.decide(truncated, &config, "b").unwrap_err();
        assert!(error.to_string().contains("expected 8 entries, received 3"));
        assert!(error.to_string().contains("(1, 1)"));
        assert!(error.to_string().contains("(5, 1)"));
    }
    #[test]
    fn validates_configuration() {
        assert!(Config::default().validate().is_ok());
        for window in [0, 101] {
            assert!(
                Config {
                    window,
                    ..Config::default()
                }
                .validate()
                .is_err()
            );
        }
        for rejection_step in [0.0, -0.1, 1.1, f64::NAN] {
            assert!(
                Config {
                    rejection_step,
                    ..Config::default()
                }
                .validate()
                .is_err()
            );
        }
    }
}
