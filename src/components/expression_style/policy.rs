//! Configured spoken-expression rules, independent speech windows and stable per-turn draws.
use crate::components::context::StoryContext;
use crate::components::error::{Error, Result};
use rand::{Rng, SeedableRng, rngs::StdRng};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub const INPUT_MARKER: &str = "\n\nRuntime 声线识别数据：\n";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    pub actor: String,
    pub definition: String,
    pub repair: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub speakers: Vec<String>,
    pub rules: Vec<Rule>,
}
#[derive(Debug, Clone)]
pub struct Config {
    pub speech_window: usize,
    pub rejection_step: f64,
    pub catalog: Catalog,
}
impl Config {
    pub fn validate(&self) -> Result<()> {
        let bad = |detail: &str| {
            Err(Error::InvalidConfiguration(format!(
                "expression_style: {detail}"
            )))
        };
        if self.speech_window == 0
            || self.speech_window > 100
            || !self.rejection_step.is_finite()
            || self.rejection_step <= 0.0
            || self.rejection_step > 1.0
        {
            return bad("requires speech_window 1..100 and rejection_step (0,1]");
        }
        let speakers: BTreeSet<_> = self.catalog.speakers.iter().collect();
        if speakers.is_empty()
            || speakers.len() != self.catalog.speakers.len()
            || speakers.iter().any(|s| s.trim().is_empty())
            || self.catalog.rules.is_empty()
        {
            return bad("requires distinct nonempty speakers and nonempty rules");
        }
        let mut ids = BTreeSet::new();
        for rule in &self.catalog.rules {
            if rule.id.trim().is_empty()
                || !ids.insert(&rule.id)
                || !speakers.contains(&rule.actor)
                || rule.definition.trim().is_empty()
                || rule.repair.trim().is_empty()
            {
                return bad("rules require unique IDs, a listed actor, definition and repair");
            }
        }
        Ok(())
    }
    pub fn validate_actors(&self, actors: &[String]) -> Result<()> {
        for actor in &self.catalog.speakers {
            if !actors.contains(actor) {
                return Err(Error::InvalidConfiguration(format!(
                    "expression_style unknown actor {actor}"
                )));
            }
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
        output.serialize_field("present", &self.is_present())?;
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
    present: bool,
    /// Exact quotation from the character's spoken words; empty when absent.
    evidence: String,
}
impl TryFrom<DetectionWire> for Detection {
    type Error = &'static str;
    fn try_from(wire: DetectionWire) -> std::result::Result<Self, Self::Error> {
        match (wire.present, wire.evidence) {
            (true, evidence) if !evidence.trim().is_empty() => Ok(Self::Present { evidence }),
            (false, evidence) if evidence.is_empty() => Ok(Self::Absent),
            _ => Err("expression_style detection requires evidence exactly when present is true"),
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
pub struct RuleAssessment {
    pub rule_id: String,
    pub actor: String,
    pub history: Vec<HistoricalDetection>,
    pub candidate: Detection,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Assessment {
    pub rules: Vec<RuleAssessment>,
}
#[derive(Debug, Clone, Serialize)]
pub struct Speech {
    pub turn: u64,
    pub utterance: usize,
    pub text: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct RuleWindow {
    pub rule: Rule,
    pub history: Vec<Speech>,
    pub candidate: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct Window {
    pub rules: Vec<RuleWindow>,
}
#[derive(Debug, Serialize)]
pub struct RuleDecision {
    pub actor: String,
    pub style: String,
    pub assessment: RuleAssessment,
    pub previous_occurrences: usize,
    pub probability: f64,
    pub roll: f64,
    pub disallowed: bool,
    pub requires_revision: bool,
    repair_instruction: String,
}
#[derive(Debug, Serialize)]
pub struct Decision {
    pub rules: Vec<RuleDecision>,
    pub requires_revision: bool,
}
/// Only actual dialogue, excluding *action* blocks, narration and other characters.
pub fn speech(narrative: &str, actor: &str) -> String {
    speech_blocks(narrative, actor).join("\n")
}
fn speech_blocks(narrative: &str, actor: &str) -> Vec<String> {
    let mut result = Vec::new();
    for line in narrative.lines() {
        if let Some(text) = crate::components::writing::dialogue_text(line, actor) {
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
        let mut rules = Vec::new();
        for rule in &config.catalog.rules {
            if context.session.player_character == rule.actor {
                continue;
            }
            let candidate = speech(candidate, &rule.actor);
            if candidate.is_empty() {
                continue;
            }
            let mut history = Vec::new();
            for t in context.transcript.iter().rev() {
                for (index, text) in speech_blocks(&t.narrative, &rule.actor)
                    .into_iter()
                    .enumerate()
                    .rev()
                {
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
            rules.push(RuleWindow {
                rule: rule.clone(),
                history,
                candidate,
            });
        }
        (!rules.is_empty()).then_some(Self { rules })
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
        let mut accepted = BTreeSet::new();
        let mut rules = Vec::new();
        for row in assessment.rules {
            let Some(window) = self
                .rules
                .iter()
                .find(|w| w.rule.id == row.rule_id && w.rule.actor == row.actor)
            else {
                return Err(invalid(format!(
                    "unexpected rule/actor {}/{}",
                    row.rule_id, row.actor
                )));
            };
            if !accepted.insert(row.rule_id.clone()) {
                return Err(invalid(format!("duplicate rule {}", row.rule_id)));
            }
            rules.push(window.decide(row, config, boundary)?);
        }
        if rules.len() != self.rules.len() {
            return Err(invalid("incomplete rule assessments".into()));
        }
        // Model response ordering must not affect decision or revision ordering.
        rules.sort_by_key(|r| self.rules.iter().position(|w| w.rule.id == r.style));
        Ok(Decision {
            requires_revision: rules.iter().any(|r| r.requires_revision),
            rules,
        })
    }
}
impl RuleWindow {
    fn decide(
        &self,
        assessment: RuleAssessment,
        config: &Config,
        boundary: &str,
    ) -> Result<RuleDecision> {
        let invalid = |detail: String| {
            Error::InvalidModelOutput(format!(
                "expression_style monitor {}: {detail}",
                self.rule.id
            ))
        };
        let expected: BTreeSet<_> = self.history.iter().map(|s| (s.turn, s.utterance)).collect();
        let mut identifiers = BTreeSet::new();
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
            reason = "history is bounded to 100 speech blocks"
        )]
        let probability = (previous_occurrences as f64 * config.rejection_step).min(1.0);
        // Preserve the established technical-rule draw; new rules use their explicit IDs.
        let seed: [u8; 32] = Sha256::digest(format!(
            "voice-v1:{boundary}:{}:{}",
            self.rule.actor, self.rule.id
        ))
        .into();
        let roll = StdRng::from_seed(seed).random::<f64>();
        let disallowed = roll < probability;
        Ok(RuleDecision {
            actor: self.rule.actor.clone(),
            style: self.rule.id.clone(),
            requires_revision: disallowed && assessment.candidate.is_present(),
            assessment,
            previous_occurrences,
            probability,
            roll,
            disallowed,
            repair_instruction: self.rule.repair.clone(),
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
        self.rules.iter().filter(|r| r.requires_revision).map(|r| format!(
            "runtime 本轮拒绝{}的表达规则 {}（近期 {} 次，概率 {:.0}%）。当前证据：{}。{}。保留已有感受、愿望、请求、有效回应、事实、动作、互动对象和局部结果；不新增笑点或换成人物招牌行为。此限制持续到本轮终稿，不重新抽签，也不借当前返修添加被禁止的表达。",
            r.actor, r.style, r.previous_occurrences, r.probability * 100.0,
            r.assessment.candidate.evidence(), r.repair_instruction
        )).collect::<Vec<_>>().join("\n")
    }
    pub fn preservation_note(&self) -> Option<String> {
        let notes: Vec<_> = self.rules.iter().filter(|r| r.disallowed && !r.requires_revision).map(|r| format!(
            "本轮 runtime 已禁止{}的表达规则 {}：{}。候选原本没有此风格；修复其他问题时也不得新引入该风格，不重新抽签。",
            r.actor, r.style, r.repair_instruction
        )).collect();
        (!notes.is_empty()).then(|| notes.join("\n"))
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;
    use crate::components::context::TranscriptTurn;
    use crate::contracts::persistence::{ArchivedTurn, Session};

    fn config() -> Config {
        Config {
            speech_window: 8,
            rejection_step: 0.25,
            catalog: serde_json::from_str(include_str!(
                "../../../prompts/review/expression-style-default.json"
            ))
            .unwrap(),
        }
    }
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
                        turn_sequence: u64::try_from(i).unwrap() + 1,
                        user_input: String::new(),
                        end_time: String::new(),
                    },
                    narrative: (*narrative).into(),
                })
                .collect(),
        }
    }
    fn detection(text: &str, present: bool) -> Detection {
        if present {
            Detection::Present {
                evidence: text.into(),
            }
        } else {
            Detection::Absent
        }
    }
    fn assessment(window: &Window, count: usize, present: bool) -> Assessment {
        Assessment {
            rules: window
                .rules
                .iter()
                .map(|rule| RuleAssessment {
                    rule_id: rule.rule.id.clone(),
                    actor: rule.rule.actor.clone(),
                    history: rule
                        .history
                        .iter()
                        .enumerate()
                        .map(|(i, s)| HistoricalDetection {
                            turn: s.turn,
                            utterance: s.utterance,
                            detection: detection(&s.text, i < count),
                        })
                        .collect(),
                    candidate: detection(&rule.candidate, present),
                })
                .collect(),
        }
    }
    #[test]
    fn windows_count_speech_blocks_skip_actions_silence_and_player() {
        assert_eq!(
            speech(
                "旁白：机能。\n巧克力：公式。\n香草：*系统启动*暖和。\n香草:*点头*喜欢。\n香草：*摇头*",
                "香草"
            ),
            "暖和。\n喜欢。"
        );
        let c = context(&[
            "香草：旧的。",
            "香草：第一句。\n香草：第二句。",
            "巧克力：你好。",
            "香草：第三句。",
        ]);
        let mut config = config();
        config.speech_window = 3;
        let window = Window::new(&c, "香草：现在。", &config).unwrap();
        assert_eq!(
            window.rules[0]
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
    fn probabilities_replay_and_revision_does_not_reroll() {
        let config = config();
        let window = Window::new(
            &context(&[
                "香草：一。",
                "香草：二。",
                "香草：三。",
                "香草：四。",
                "香草：五。",
            ]),
            "香草：机能停止。",
            &config,
        )
        .unwrap();
        for count in 0..=5 {
            let a = assessment(&window, count, true);
            let d = window.decide(a.clone(), &config, "boundary").unwrap();
            let replay = window.decide(a, &config, "boundary").unwrap();
            assert_eq!(d.rules[0].previous_occurrences, count);
            assert_eq!(
                d.rules[0].probability,
                (f64::from(u32::try_from(count).unwrap()) * 0.25).min(1.0)
            );
            assert_eq!(d.rules[0].roll, replay.rules[0].roll);
            let original_roll =
                StdRng::from_seed(Sha256::digest("voice-v1:boundary:香草:technical").into())
                    .random::<f64>();
            assert_eq!(d.rules[0].roll, original_roll);
            if count == 0 {
                assert!(!d.requires_revision);
            }
            if count >= 4 {
                assert!(d.requires_revision);
                assert!(d.repair().contains("不重新抽签"));
            }
        }
        let d = window
            .decide(assessment(&window, 5, false), &config, "boundary")
            .unwrap();
        assert!(!d.requires_revision);
        assert!(
            d.preservation_note()
                .unwrap()
                .contains("修复其他问题时也不得新引入该风格，不重新抽签")
        );
    }
    #[test]
    fn extensions_have_separate_speakers_rules_and_order_independent_decisions() {
        let mut config = config();
        config.catalog.rules.push(Rule {
            id: "lecture".into(),
            actor: "红豆".into(),
            definition: "讲课式解释".into(),
            repair: "换成自己的简短感受".into(),
        });
        config.validate().unwrap();
        let window = Window::new(
            &context(&["香草：一。\n红豆：二。"]),
            "香草：三。\n红豆：四。",
            &config,
        )
        .unwrap();
        assert_eq!(window.rules.len(), 2);
        assert_eq!(window.rules[1].history[0].text, "二。");
        let mut a = assessment(&window, 1, true);
        let forward = window.decide(a.clone(), &config, "b").unwrap();
        a.rules.reverse();
        assert_eq!(
            serde_json::to_value(forward).unwrap(),
            serde_json::to_value(window.decide(a, &config, "b").unwrap()).unwrap()
        );
        let input = window.input().unwrap();
        config.catalog.rules[1].definition = "只在非工作场合解释".into();
        let changed = Window::new(
            &context(&["香草：一。\n红豆：二。"]),
            "香草：三。\n红豆：四。",
            &config,
        )
        .unwrap();
        assert_ne!(input, changed.input().unwrap());
    }
    #[test]
    fn rejects_unknown_rule_actor_missing_duplicate_or_fabricated_evidence() {
        let config = config();
        let window =
            Window::new(&context(&["香草：一。\n香草：二。"]), "香草：三。", &config).unwrap();
        let valid = assessment(&window, 2, true);
        assert!(window.decide(valid.clone(), &config, "b").is_ok());
        let mut wrong = valid.clone();
        wrong.rules[0].rule_id = "unknown".into();
        assert!(window.decide(wrong, &config, "b").is_err());
        let mut wrong = valid.clone();
        wrong.rules[0].actor = "红豆".into();
        assert!(window.decide(wrong, &config, "b").is_err());
        let mut wrong = valid.clone();
        wrong.rules.push(wrong.rules[0].clone());
        assert!(window.decide(wrong, &config, "b").is_err());
        assert!(
            window
                .decide(Assessment { rules: vec![] }, &config, "b")
                .is_err()
        );
        let mut wrong = valid.clone();
        wrong.rules[0].history.pop();
        assert!(window.decide(wrong, &config, "b").is_err());
        let mut wrong = valid.clone();
        wrong.rules[0].history[1] = wrong.rules[0].history[0].clone();
        assert!(window.decide(wrong, &config, "b").is_err());
        let mut wrong = valid;
        wrong.rules[0].candidate = Detection::Present {
            evidence: "旁白分析".into(),
        };
        assert!(window.decide(wrong, &config, "b").is_err());
        for invalid in [
            serde_json::json!({"present":false,"evidence":"三。"}),
            serde_json::json!({"present":true,"evidence":""}),
            serde_json::json!({"present":true,"evidence":"  "}),
        ] {
            assert!(serde_json::from_value::<Detection>(invalid).is_err());
        }
    }
    #[test]
    fn validates_catalog_and_parameters() {
        let valid = config();
        valid.validate().unwrap();
        let mut invalid = valid.clone();
        invalid.catalog.rules[0].actor = "unknown".into();
        assert!(invalid.validate().is_err());
        let mut invalid = valid.clone();
        invalid.catalog.rules.push(invalid.catalog.rules[0].clone());
        assert!(invalid.validate().is_err());
        let mut invalid = valid.clone();
        invalid.catalog.rules[0].definition.clear();
        assert!(invalid.validate().is_err());
        for window in [0, 101] {
            let mut invalid = valid.clone();
            invalid.speech_window = window;
            assert!(invalid.validate().is_err());
        }
        for step in [0.0, -0.1, 1.1, f64::NAN] {
            let mut invalid = valid.clone();
            invalid.rejection_step = step;
            assert!(invalid.validate().is_err());
        }
    }
}
