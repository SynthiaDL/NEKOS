//! Runtime frequency control for Vanilla's technical register, based on committed speech.
use crate::components::error::Error;
use crate::components::error::Result;
use rand::{Rng, SeedableRng, rngs::StdRng};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::components::context::StoryContext;

pub const INPUT_MARKER: &str = "\n\nRuntime 声线识别数据：\n";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(rename = "window")]
    pub speech_window: usize,
    pub rejection_step: f64,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            speech_window: 8,
            rejection_step: 0.25,
        }
    }
}
impl Config {
    pub fn validate(&self) -> Result<()> {
        if self.speech_window == 0
            || self.speech_window > 100
            || !self.rejection_step.is_finite()
            || self.rejection_step <= 0.0
            || self.rejection_step > 1.0
        {
            return Err(Error::InvalidConfiguration(
                "expression_style_monitor requires speech_window 1..100 and rejection_step (0,1]"
                    .into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(try_from = "DetectionWire")]
#[schemars(with = "DetectionWire")]
pub enum Detection {
    Absent,
    Present { evidence: String },
}
impl Serialize for Detection {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct as _;
        let mut output = serializer.serialize_struct("DetectionWire", 2)?;
        output.serialize_field("technical", &self.is_present())?;
        output.serialize_field("evidence", self.evidence())?;
        output.end()
    }
}
impl Detection {
    pub fn is_present(&self) -> bool {
        matches!(self, Self::Present { .. })
    }
    pub fn evidence(&self) -> &str {
        match self {
            Self::Absent => "",
            Self::Present { evidence } => evidence,
        }
    }
}
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "Detection")]
struct DetectionWire {
    technical: bool,
    /// Exact quotation from the character's spoken words; empty when absent.
    evidence: String,
}
impl TryFrom<DetectionWire> for Detection {
    type Error = &'static str;
    fn try_from(wire: DetectionWire) -> std::result::Result<Self, Self::Error> {
        match (wire.technical, wire.evidence) {
            (true, evidence) if !evidence.trim().is_empty() => Ok(Self::Present { evidence }),
            (false, evidence) if evidence.is_empty() => Ok(Self::Absent),
            _ => Err("expression_style detection requires evidence exactly when technical is true"),
        }
    }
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
        if let Some(text) = crate::components::writing::dialogue_text(line, "香草") {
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
    pub fn new(context: &StoryContext, candidate: &str, config: &Config) -> Option<Self> {
        if context.session.player_character == "香草" {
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
                if history.len() == config.speech_window {
                    break;
                }
            }
            if history.len() == config.speech_window {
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
        let invalid = |detail: String| {
            Error::InvalidModelOutput(format!("expression_style monitor: {detail}"))
        };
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
            .filter(|d| d.detection.is_present())
            .count();
        #[allow(
            clippy::cast_precision_loss,
            reason = "an in-memory history count cannot practically exceed f64's exact integer range"
        )]
        let probability = (previous_occurrences as f64 * config.rejection_step).min(1.0);
        // Preserve the established draw identity across the component rename.
        let seed: [u8; 32] = Sha256::digest(format!("voice-v1:{boundary}:香草:technical")).into();
        let roll = StdRng::from_seed(seed).random::<f64>();
        let disallowed = roll < probability;
        Ok(Decision {
            actor: "香草",
            style: "technical",
            requires_revision: disallowed && assessment.candidate.is_present(),
            assessment,
            previous_occurrences,
            probability,
            roll,
            disallowed,
        })
    }
}

fn valid_detection(detection: &Detection, source: &str) -> bool {
    match detection {
        Detection::Absent => true,
        Detection::Present { evidence } => !evidence.trim().is_empty() && source.contains(evidence),
    }
}

impl Decision {
    pub fn repair(&self) -> String {
        format!(
            "runtime 本轮拒绝香草的技术腔发言（近期 {} 次，概率 {:.0}%）。当前证据：{}。只将她的技术报告/参数公式/机器运行式说法改为共同指南规定的朴素、简短的日常表达，保留已有感受、愿望、请求、有效回应、事实、动作、互动对象和局部结果；不新增笑点或换成人物招牌行为。此限制持续到本轮终稿，不重新抽签，也不借当前返修添加新的技术腔。",
            self.previous_occurrences,
            self.probability * 100.0,
            self.assessment.candidate.evidence()
        )
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;
    use crate::components::context::TranscriptTurn;
    use crate::contracts::persistence::ArchivedTurn;
    use crate::contracts::persistence::Session;

    fn context(rows: &[&str]) -> StoryContext {
        StoryContext {
            session: Session {
                id: "session".into(),
                player_character: "嘉祥".into(),
                scene_id: None,
                fork_origin: None,
                last_turn_id: None,
                context_revision: 0,
            },
            current_time: String::new(),
            scene_context: String::new(),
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
        if technical {
            Detection::Present {
                evidence: text.into(),
            }
        } else {
            Detection::Absent
        }
    }

    fn assessment(speech_window: &Window, count: usize, candidate: bool) -> Assessment {
        Assessment {
            history: speech_window
                .history
                .iter()
                .enumerate()
                .map(|(i, s)| HistoricalDetection {
                    turn: s.turn,
                    utterance: s.utterance,
                    detection: detection(&s.text, i < count),
                })
                .collect(),
            candidate: detection(&speech_window.candidate, candidate),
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
            speech_window: 3,
            ..Config::default()
        };
        let speech_window = Window::new(&c, "香草：现在。", &config).unwrap();
        assert_eq!(
            speech_window
                .history
                .iter()
                .map(|s| (s.turn, s.utterance, s.text.as_str()))
                .collect::<Vec<_>>(),
            vec![(2, 1, "第一句。"), (2, 2, "第二句。"), (4, 1, "第三句。")]
        );
        assert!(Window::new(&c, "香草：*点头*", &config).is_none());
        assert!(Window::new(&c, "巧克力：现在。", &config).is_none());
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
        let speech_window = Window::new(&c, "香草：机能停止。", &config).unwrap();
        for count in 0..=5 {
            let a = assessment(&speech_window, count, true);
            let decision = speech_window
                .decide(a.clone(), &config, "boundary")
                .unwrap();
            let replay = speech_window.decide(a, &config, "boundary").unwrap();
            assert_eq!(decision.previous_occurrences, count);
            assert_eq!(
                decision.probability,
                (f64::from(u32::try_from(count).unwrap()) * 0.25).min(1.0)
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
        let natural = speech_window
            .decide(assessment(&speech_window, 5, false), &config, "boundary")
            .unwrap();
        assert!(natural.disallowed);
        assert!(!natural.requires_revision);
    }
    #[test]
    fn rejects_incomplete_duplicate_and_fabricated_evidence() {
        let config = Config::default();
        let speech_window =
            Window::new(&context(&["香草：一。\n香草：二。"]), "香草：三。", &config).unwrap();
        let valid = assessment(&speech_window, 2, true);
        assert!(speech_window.decide(valid.clone(), &config, "b").is_ok());
        let mut missing = valid.clone();
        missing.history.pop();
        assert!(speech_window.decide(missing, &config, "b").is_err());
        let mut duplicate = valid.clone();
        duplicate.history[1] = duplicate.history[0].clone();
        assert!(speech_window.decide(duplicate, &config, "b").is_err());
        let mut fabricated = valid.clone();
        fabricated.candidate = Detection::Present {
            evidence: "旁白的分析".into(),
        };
        assert!(speech_window.decide(fabricated, &config, "b").is_err());
        let mut wrong_turn = valid;
        wrong_turn.history[0].turn = 100;
        assert!(speech_window.decide(wrong_turn, &config, "b").is_err());
        for invalid in [
            serde_json::json!({"technical": false, "evidence": "三。"}),
            serde_json::json!({"technical": true, "evidence": ""}),
        ] {
            assert!(serde_json::from_value::<Detection>(invalid).is_err());
        }
    }
    #[test]
    fn detection_wire_keeps_presence_and_evidence_together() {
        for value in [
            serde_json::json!({"technical": false, "evidence": ""}),
            serde_json::json!({"technical": true, "evidence": "机能停止。"}),
        ] {
            let detection: Detection = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(detection).unwrap(), value);
        }
        assert!(
            serde_json::from_value::<Detection>(
                serde_json::json!({"technical": true, "evidence": "  "})
            )
            .is_err()
        );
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
        let speech_window = Window::new(&c, "香草：现在。", &config).unwrap();
        let complete = assessment(&speech_window, 0, false);
        assert!(speech_window.decide(complete.clone(), &config, "b").is_ok());
        let mut truncated = complete;
        // A five-turn audit speech_window contains only three of the eight speech blocks.
        truncated.history.retain(|row| row.turn >= 6);
        let error = speech_window.decide(truncated, &config, "b").unwrap_err();
        assert!(error.to_string().contains("expected 8 entries, received 3"));
        assert!(error.to_string().contains("(1, 1)"));
        assert!(error.to_string().contains("(5, 1)"));
    }
    #[test]
    fn validates_configuration() {
        assert!(Config::default().validate().is_ok());
        for speech_window in [0, 101] {
            assert!(
                Config {
                    speech_window,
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
