use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::{Error, Result};

fn default_facet_cap() -> u32 {
    7
}

#[derive(Debug, Clone)]
pub struct PromptConfig {
    pub writer: WriterPrompt,
    pub corrector: CorrectorPrompt,
    pub director: DirectorPrompt,
}

#[derive(Debug, Clone)]
pub struct WriterPrompt {
    pub instructions: String,
    pub options_enabled: bool,
    pub thinking_enabled: bool,
    pub replay_thought_signatures: bool,
}

#[derive(Debug, Clone)]
pub struct CorrectorPrompt {
    pub instructions: String,
    pub audits: Vec<AuditPrompt>,
    pub sliding_window_turns: usize,
    pub verification: String,
}

#[derive(Debug, Clone)]
pub struct DirectorPrompt {
    pub interaction_instructions: String,
    pub facet_instructions: String,
    pub facet_compensation_cap: u32,
    pub enabled: bool,
    pub instructions: String,
    pub max_options: usize,
    pub max_contingency_nodes: usize,
    pub max_plan_attempts: usize,
    pub social_hazard: Vec<u32>,
    pub continue_weight: u32,
    pub new_weight: u32,
    pub player_npc_weight: u32,
    pub npc_npc_weight: u32,
    pub group_weight: u32,
    pub everyday_weight: u32,
    pub character_revealing_weight: u32,
    pub escalation_weight: u32,
    pub pending_limit_per_character: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditPrompt {
    pub name: String,
    pub question: String,
    #[serde(default)]
    pub full_context: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPromptConfig {
    version: u32,
    shared_instructions_file: PathBuf,
    writer: RawWriterPrompt,
    corrector: RawCorrectorPrompt,
    #[serde(default)]
    director: Option<RawDirectorPrompt>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWriterPrompt {
    instructions_file: PathBuf,
    #[serde(default)]
    options_enabled: bool,
    #[serde(default = "default_true")]
    thinking_enabled: bool,
    #[serde(default = "default_true")]
    replay_thought_signatures: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCorrectorPrompt {
    instructions_file: PathBuf,
    audits: Vec<AuditPrompt>,
    #[serde(default = "default_sliding_window_turns")]
    sliding_window_turns: usize,
    verification: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDirectorPrompt {
    #[serde(default)]
    interaction_instructions_file: Option<PathBuf>,
    #[serde(default)]
    facet_instructions_file: Option<PathBuf>,
    #[serde(default = "default_facet_cap")]
    facet_compensation_cap: u32,
    #[serde(default)]
    enabled: bool,
    instructions_file: PathBuf,
    #[serde(default = "default_director_max_options")]
    max_options: usize,
    #[serde(default = "default_max_contingency_nodes")]
    max_contingency_nodes: usize,
    #[serde(default = "default_max_plan_attempts")]
    max_plan_attempts: usize,
    #[serde(default = "default_social_hazard")]
    social_hazard: Vec<u32>,
    #[serde(default = "default_continue_weight")]
    continue_weight: u32,
    #[serde(default = "default_new_weight")]
    new_weight: u32,
    #[serde(default = "default_player_npc_weight")]
    player_npc_weight: u32,
    #[serde(default = "default_npc_npc_weight")]
    npc_npc_weight: u32,
    #[serde(default = "default_group_weight")]
    group_weight: u32,
    #[serde(default = "default_everyday_weight")]
    everyday_weight: u32,
    #[serde(default = "default_character_revealing_weight")]
    character_revealing_weight: u32,
    #[serde(default = "default_escalation_weight")]
    escalation_weight: u32,
    #[serde(default = "default_pending_limit")]
    pending_limit_per_character: usize,
}

const fn default_sliding_window_turns() -> usize {
    5
}

const fn default_director_max_options() -> usize {
    5
}

const fn default_max_contingency_nodes() -> usize {
    3
}
const fn default_max_plan_attempts() -> usize {
    3
}
fn default_social_hazard() -> Vec<u32> {
    vec![35, 55, 75, 90]
}
const fn default_continue_weight() -> u32 {
    60
}
const fn default_new_weight() -> u32 {
    40
}
const fn default_player_npc_weight() -> u32 {
    45
}
const fn default_npc_npc_weight() -> u32 {
    40
}
const fn default_group_weight() -> u32 {
    15
}
const fn default_everyday_weight() -> u32 {
    55
}
const fn default_character_revealing_weight() -> u32 {
    35
}
const fn default_escalation_weight() -> u32 {
    10
}
const fn default_pending_limit() -> usize {
    2
}

const fn default_true() -> bool {
    true
}

const REQUIRED_AUDITS: [&str; 7] = [
    "continuity_reality",
    "provenance_authority",
    "stable_character",
    "response_selection_drift",
    "conditional_performance",
    "interaction_continuity",
    "director_fulfillment",
];

impl PromptConfig {
    pub fn load(path: &Path) -> Result<Self> {
        let source = std::fs::read_to_string(path)?;
        let raw: RawPromptConfig = toml::from_str(&source)?;
        if raw.version != 4 {
            return Err(Error::InvalidPromptConfig(format!(
                "unsupported version {}; expected 4",
                raw.version
            )));
        }
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        let shared = read_prompt(base, &raw.shared_instructions_file)?;
        let writer = WriterPrompt {
            instructions: combine(&shared, &read_prompt(base, &raw.writer.instructions_file)?),
            options_enabled: raw.writer.options_enabled,
            thinking_enabled: raw.writer.thinking_enabled,
            replay_thought_signatures: raw.writer.replay_thought_signatures,
        };
        let corrector = CorrectorPrompt {
            instructions: combine(
                &shared,
                &read_prompt(base, &raw.corrector.instructions_file)?,
            ),
            audits: raw.corrector.audits,
            sliding_window_turns: raw.corrector.sliding_window_turns,
            verification: raw.corrector.verification,
        };
        let director = match raw.director {
            Some(director) => DirectorPrompt {
                interaction_instructions: combine(
                    &shared,
                    &match &director.interaction_instructions_file {
                        Some(path) => read_prompt(base, path)?,
                        None => include_str!("../prompts/director-interaction-runtime.md").into(),
                    },
                ),
                facet_instructions: combine(
                    &shared,
                    &match &director.facet_instructions_file {
                        Some(path) => read_prompt(base, path)?,
                        None => include_str!("../prompts/director-facet-runtime.md").into(),
                    },
                ),
                facet_compensation_cap: director.facet_compensation_cap,
                enabled: director.enabled,
                instructions: combine(&shared, &read_prompt(base, &director.instructions_file)?),
                max_options: director.max_options,
                max_contingency_nodes: director.max_contingency_nodes,
                max_plan_attempts: director.max_plan_attempts,
                social_hazard: director.social_hazard,
                continue_weight: director.continue_weight,
                new_weight: director.new_weight,
                player_npc_weight: director.player_npc_weight,
                npc_npc_weight: director.npc_npc_weight,
                group_weight: director.group_weight,
                everyday_weight: director.everyday_weight,
                character_revealing_weight: director.character_revealing_weight,
                escalation_weight: director.escalation_weight,
                pending_limit_per_character: director.pending_limit_per_character,
            },
            None => DirectorPrompt {
                interaction_instructions: combine(
                    &shared,
                    include_str!("../prompts/director-interaction-runtime.md"),
                ),
                facet_instructions: combine(
                    &shared,
                    include_str!("../prompts/director-facet-runtime.md"),
                ),
                facet_compensation_cap: default_facet_cap(),
                enabled: false,
                instructions: String::new(),
                max_options: default_director_max_options(),
                max_contingency_nodes: default_max_contingency_nodes(),
                max_plan_attempts: default_max_plan_attempts(),
                social_hazard: default_social_hazard(),
                continue_weight: default_continue_weight(),
                new_weight: default_new_weight(),
                player_npc_weight: default_player_npc_weight(),
                npc_npc_weight: default_npc_npc_weight(),
                group_weight: default_group_weight(),
                everyday_weight: default_everyday_weight(),
                character_revealing_weight: default_character_revealing_weight(),
                escalation_weight: default_escalation_weight(),
                pending_limit_per_character: default_pending_limit(),
            },
        };
        let config = Self {
            writer,
            corrector,
            director,
        };
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<()> {
        if self.director.facet_compensation_cap > 1000 {
            return Err(Error::InvalidPromptConfig(
                "facet_compensation_cap must be <= 1000".into(),
            ));
        }
        require("writer.instructions", &self.writer.instructions)?;
        require("corrector.instructions", &self.corrector.instructions)?;
        require("corrector.verification", &self.corrector.verification)?;
        if self.director.enabled {
            require("director.instructions", &self.director.instructions)?;
        }
        if !(2..=10).contains(&self.director.max_options) {
            return Err(Error::InvalidPromptConfig(
                "director.max_options must be between 2 and 10".into(),
            ));
        }
        if !(1..=3).contains(&self.director.max_contingency_nodes)
            || !(1..=5).contains(&self.director.max_plan_attempts)
            || self.director.pending_limit_per_character == 0
        {
            return Err(Error::InvalidPromptConfig(
                "director node/attempt/pending limits are invalid".into(),
            ));
        }
        if self.director.social_hazard.is_empty()
            || self.director.social_hazard.iter().any(|value| *value > 100)
            || self
                .director
                .social_hazard
                .windows(2)
                .any(|pair| pair[0] > pair[1])
        {
            return Err(Error::InvalidPromptConfig(
                "director.social_hazard must be nonempty, nondecreasing, and within 0..=100".into(),
            ));
        }
        for (name, total) in [
            (
                "continue/new",
                self.director.continue_weight + self.director.new_weight,
            ),
            (
                "social edges",
                self.director.player_npc_weight
                    + self.director.npc_npc_weight
                    + self.director.group_weight,
            ),
            (
                "social novelty",
                self.director.everyday_weight
                    + self.director.character_revealing_weight
                    + self.director.escalation_weight,
            ),
        ] {
            if total != 100 {
                return Err(Error::InvalidPromptConfig(format!(
                    "director {name} weights must total 100, got {total}"
                )));
            }
        }
        let audit_names = self
            .corrector
            .audits
            .iter()
            .map(|audit| audit.name.as_str())
            .collect::<Vec<_>>();
        if audit_names != REQUIRED_AUDITS {
            return Err(Error::InvalidPromptConfig(format!(
                "corrector.audits must contain these specialist questions in order: {}",
                REQUIRED_AUDITS.join(", ")
            )));
        }
        if self.corrector.sliding_window_turns == 0 {
            return Err(Error::InvalidPromptConfig(
                "corrector.sliding_window_turns must be greater than zero".into(),
            ));
        }
        for audit in &self.corrector.audits {
            if audit.name == "director_fulfillment" && audit.full_context {
                return Err(Error::InvalidPromptConfig(
                    "director_fulfillment must use local context".into(),
                ));
            }
            require("corrector.audit.name", &audit.name)?;
            require("corrector.audit.question", &audit.question)?;
        }
        Ok(())
    }
}

fn read_prompt(base: &Path, path: &Path) -> Result<String> {
    let resolved = if path.is_absolute() {
        path.to_owned()
    } else {
        base.join(path)
    };
    std::fs::read_to_string(&resolved).map_err(|error| {
        Error::InvalidPromptConfig(format!("cannot read {}: {error}", resolved.display()))
    })
}

fn require(name: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() {
        Err(Error::InvalidPromptConfig(format!(
            "{name} must not be empty"
        )))
    } else {
        Ok(())
    }
}

fn combine(shared: &str, role_specific: &str) -> String {
    format!("{}\n\n{}", shared.trim_end(), role_specific.trim_start())
}

#[cfg(test)]
mod tests {
    use super::{AuditPrompt, PromptConfig, RawCorrectorPrompt, RawWriterPrompt};

    #[test]
    fn corrector_window_defaults_to_five_turns() {
        let raw: RawCorrectorPrompt = toml::from_str(
            r#"
                instructions_file = "critic.md"
                verification = "verify"
                audits = []
            "#,
        )
        .unwrap();
        let audit: AuditPrompt = toml::from_str(
            r#"
                name = "character"
                question = "check"
            "#,
        )
        .unwrap();

        assert_eq!(raw.sliding_window_turns, 5);
        assert!(!audit.full_context);
    }

    #[test]
    fn writer_thinking_controls_default_to_enabled() {
        let raw: RawWriterPrompt = toml::from_str(
            r#"
                instructions_file = "writer.md"
            "#,
        )
        .unwrap();

        assert!(raw.thinking_enabled);
        assert!(raw.replay_thought_signatures);
    }

    #[test]
    fn bundled_prompt_config_is_complete_v4_with_director_v2() {
        let prompts = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
        let shared_marker = "时雨是人类女性，是嘉祥有血缘关系的亲妹妹";
        assert!(prompts.writer.instructions.contains(shared_marker));
        assert!(prompts.corrector.instructions.contains(shared_marker));
        assert!(
            prompts
                .writer
                .instructions
                .starts_with("# NEKOPARA Post-Vol. 4 Shared")
        );
        assert!(
            prompts
                .corrector
                .instructions
                .starts_with("# NEKOPARA Post-Vol. 4 Shared")
        );
        assert_eq!(prompts.corrector.sliding_window_turns, 5);
        assert!(prompts.writer.thinking_enabled);
        assert!(prompts.writer.replay_thought_signatures);
        assert_eq!(
            prompts
                .corrector
                .audits
                .iter()
                .map(|audit| audit.name.as_str())
                .collect::<Vec<_>>(),
            super::REQUIRED_AUDITS
        );
        assert!(prompts.corrector.audits[0].full_context);
        assert!(prompts.corrector.audits[1].full_context);
        assert!(prompts.corrector.audits[5].full_context);
        assert!(
            prompts.corrector.audits[2..5]
                .iter()
                .all(|audit| !audit.full_context)
        );
        assert!(prompts.director.enabled);
        assert_eq!(prompts.director.max_options, 10);
        assert!(
            prompts
                .director
                .instructions
                .contains("Contingency Director")
        );
        assert!(
            prompts
                .director
                .facet_instructions
                .contains("不看本轮 Writer 初稿")
        );
        assert_eq!(prompts.director.facet_compensation_cap, 7);
        assert!(!prompts.corrector.audits[6].full_context);
        assert!(
            prompts
                .director
                .instructions
                .contains("uniform_permutation")
        );
        assert!(!prompts.director.instructions.contains("ambient_event`"));
        assert_eq!(prompts.director.social_hazard, [35, 55, 75, 90]);
        assert_eq!(prompts.director.player_npc_weight, 45);
        assert_eq!(prompts.director.npc_npc_weight, 40);
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn bundled_specialist_prompts_keep_hard_audit_procedures() {
        let prompts = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
        let audits = &prompts.corrector.audits;

        assert!(
            prompts
                .writer
                .instructions
                .contains("稳定欲望当场形成新的明确意图")
        );
        assert!(
            prompts
                .writer
                .instructions
                .contains("明确的关系意图在得到满足、受阻、修改或撤回前持续有效")
        );
        assert!(
            prompts
                .writer
                .instructions
                .contains("本轮输入不重置当前互动焦点")
        );
        assert!(
            prompts
                .writer
                .instructions
                .contains("同一人物可以在一轮中再次发言")
        );
        assert!(!prompts.writer.instructions.contains("反事实检查"));
        assert!(
            !prompts
                .writer
                .instructions
                .contains("没有眼前的具体机会或障碍")
        );
        assert!(
            !prompts
                .writer
                .instructions
                .contains("其他在场者只有在这次互动与自己的既有愿望发生关系时才介入")
        );
        assert!(
            !prompts
                .writer
                .instructions
                .contains("既有核心关系和嘉祥的个人承诺")
        );
        assert!(audits[0].question.contains("客观世界状态"));
        assert!(audits[0].question.contains("一般情况下自然完成"));
        assert!(audits[0].question.contains("elapsed_minutes"));
        assert!(audits[0].question.contains("感官结果"));
        assert!(audits[0].question.contains("provisional"));
        assert!(audits[0].question.contains("director_rejections"));
        assert!(audits[0].question.contains("对同一声明只报告一次"));
        assert!(audits[1].question.contains("信息与决定的来源"));
        assert!(audits[1].question.contains("嘉祥的发言、回应、自愿配合"));
        assert!(audits[2].question.contains("身份、物种、亲属与恋爱关系"));
        assert!(audits[2].question.contains("长期欲望和价值"));
        assert!(audits[2].question.contains("不判断本轮刺激"));
        assert!(
            audits[2]
                .question
                .contains("不分配前景、台词或人物侧面配额")
        );
        assert!(!audits[2].question.contains("持续退化成纯工具职责"));
        assert!(
            audits[3]
                .question
                .contains("先假定候选的单次反应有当前触发")
        );
        assert!(audits[3].question.contains("只有以下条件同时成立"));
        assert!(audits[3].question.contains("不得凭空创造替代事件"));
        assert!(audits[4].question.contains("具体触发条件"));
        assert!(audits[4].question.contains("只做单轮隔离检查"));
        assert!(
            audits[4]
                .question
                .contains("不要因为近期相同反应出现过多次而判错")
        );
        assert!(audits[4].question.contains("紧邻动作中明确结束"));
        assert!(audits[4].question.contains("一次非排他的普通触碰"));
        assert!(audits[4].question.contains("最低语义响应"));
        assert!(
            audits[4]
                .question
                .contains("若删去关键刺激后同一反应几乎仍可原样成立")
        );
        assert!(audits[4].question.contains("不要把最低响应扩张成全员反应"));
        assert!(audits[4].question.contains("不要求提高音量、增加篇幅"));
        assert!(audits[4].question.contains("不因候选没有写吃醋而要求补写"));
        assert!(
            audits[5]
                .question
                .contains("可由历史与候选直接核对的互动连续性")
        );
        assert!(audits[5].question.contains("位置或分组不能无声改变"));
        assert!(audits[5].question.contains("已启动的动作不能无声丢失"));
        assert!(
            audits[5]
                .question
                .contains("明确表达的具体意图在得到满足、明确受阻、被本人修改或主动撤回前持续有效")
        );
        assert!(audits[5].question.contains("独立个人选择必须由本人作出"));
        assert!(audits[5].question.contains("只有嘉祥能决定"));
        assert!(audits[5].question.contains("不判断谁应该进入前景"));
        assert!(audits[5].question.contains("不负责创造新意图或替代剧情"));
        assert!(!audits[5].question.contains("逐拍承接"));
        assert!(!audits[5].question.contains("能力只影响"));
        assert!(
            prompts
                .corrector
                .instructions
                .contains("不能叠加若干无证据假设替候选补洞")
        );
    }
}
