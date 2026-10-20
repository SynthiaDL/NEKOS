use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::{Error, Result};

#[derive(Debug, Clone)]
pub struct PromptConfig {
    pub drama_designer: Option<crate::domain::drama::DramaConfig>,
    pub planner: Option<PlannerPrompt>,
    pub writer: WriterPrompt,
    pub corrector: CorrectorPrompt,
}

#[derive(Debug, Clone)]
pub struct PlannerPrompt {
    pub instructions: String,
    pub characters: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct WriterPrompt {
    pub instructions: String,
    pub expression_styles: Option<crate::domain::expression::ExpressionConfig>,
    pub options_enabled: bool,
    pub thinking_enabled: bool,
    pub revision_thought_signatures: bool,
    /// Appended to every draft and revision input; rules here act on the current turn.
    pub turn_reminder: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CorrectorPrompt {
    pub instructions: String,
    pub voice_monitor: Option<crate::domain::voice_monitor::Config>,
    /// Shared-category suppression and relation recognition (docs/voice-stance-balance.md).
    pub balance: Option<crate::domain::balance::Config>,
    pub audits: Vec<AuditPrompt>,
    pub sliding_window_turns: usize,
    pub verification: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditPrompt {
    pub name: String,
    pub task: crate::components::review::client::AuditTask,
    pub question: String,
    #[serde(default)]
    pub full_context: bool,
}
impl CorrectorPrompt {
    pub fn continuity(&self) -> Result<&AuditPrompt> {
        let mut matching = self
            .audits
            .iter()
            .filter(|p| p.task == crate::components::review::client::AuditTask::Continuity);
        let prompt = matching
            .next()
            .ok_or_else(|| Error::InvalidPromptConfig("missing continuity audit task".into()))?;
        if matching.next().is_some() {
            return Err(Error::InvalidPromptConfig(
                "duplicate continuity audit task".into(),
            ));
        }
        Ok(prompt)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPromptConfig {
    drama_designer: Option<RawDrama>,
    version: u32,
    shared_instructions_file: PathBuf,
    writer: RawWriterPrompt,
    corrector: RawCorrectorPrompt,
    planner: Option<RawPlannerPrompt>,
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawDrama {
    event_designer: crate::domain::drama::events::DesignerConfig,
    event_instructions_file: Option<PathBuf>,
    opening_review_instructions_file: Option<PathBuf>,
    opening_revision_instructions_file: Option<PathBuf>,
    coupling_instructions_file: Option<PathBuf>,
    intervention: Option<crate::domain::drama::InterventionConfig>,
    enabled: bool,
    catalog_file: PathBuf,
    characterization_catalog_file: Option<PathBuf>,
    characterizations_enabled: bool,
    turn_pressure: f64,
    minute_cap: f64,
    minutes_per_pressure: f64,
    probability_divisor: Option<f64>,
    history_window: usize,
    cast_weights: [u32; 3],
}

impl Default for RawDrama {
    fn default() -> Self {
        Self {
            event_designer: crate::domain::drama::events::DesignerConfig::default(),
            event_instructions_file: None,
            opening_review_instructions_file: None,
            opening_revision_instructions_file: None,
            coupling_instructions_file: None,
            intervention: None,
            enabled: true,
            catalog_file: PathBuf::new(),
            characterization_catalog_file: None,
            characterizations_enabled: false,
            turn_pressure: 1.0,
            minute_cap: 30.0,
            minutes_per_pressure: 5.0,
            probability_divisor: None,
            history_window: 8,
            cast_weights: [1, 2, 1],
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPlannerPrompt {
    #[serde(default = "default_true")]
    enabled: bool,
    instructions_file: PathBuf,
    characters: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWriterPrompt {
    instructions_file: PathBuf,
    expression_styles: Option<RawExpressionStyles>,
    #[serde(default)]
    options_enabled: bool,
    #[serde(default = "default_true")]
    thinking_enabled: bool,
    #[serde(default = "default_true")]
    revision_thought_signatures: bool,
    turn_reminder_file: Option<PathBuf>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawExpressionStyles {
    #[serde(default = "default_true")]
    enabled: bool,
    shared_catalog_file: PathBuf,
    #[serde(default)]
    character_catalog_files: Vec<PathBuf>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCorrectorPrompt {
    instructions_file: PathBuf,
    voice_monitor: Option<crate::domain::voice_monitor::Config>,
    balance: Option<crate::domain::balance::RawConfig>,
    audits: Vec<AuditPrompt>,
    #[serde(default = "default_sliding_window_turns")]
    sliding_window_turns: usize,
    verification: String,
}

const fn default_sliding_window_turns() -> usize {
    5
}
const fn default_true() -> bool {
    true
}

impl PromptConfig {
    #[allow(clippy::too_many_lines)]
    pub fn load(path: &Path) -> Result<Self> {
        let source = std::fs::read_to_string(path)?;
        let raw: RawPromptConfig = toml::from_str(&source)?;
        if raw.version != 16 {
            return Err(Error::InvalidPromptConfig(format!(
                "unsupported version {}; only v16 is supported",
                raw.version
            )));
        }
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        let shared = read_prompt(base, &raw.shared_instructions_file)?;
        let writer = WriterPrompt {
            instructions: combine(&shared, &read_prompt(base, &raw.writer.instructions_file)?),
            expression_styles: raw
                .writer
                .expression_styles
                .filter(|s| s.enabled)
                .map(|s| {
                    crate::domain::expression::ExpressionConfig::load(
                        &base.join(s.shared_catalog_file),
                        &s.character_catalog_files
                            .into_iter()
                            .map(|p| base.join(p))
                            .collect::<Vec<_>>(),
                    )
                })
                .transpose()?,
            options_enabled: raw.writer.options_enabled,
            thinking_enabled: raw.writer.thinking_enabled,
            revision_thought_signatures: raw.writer.revision_thought_signatures,
            turn_reminder: raw
                .writer
                .turn_reminder_file
                .map(|path| read_prompt(base, &path))
                .transpose()?,
        };
        let mut corrector = CorrectorPrompt {
            voice_monitor: raw.corrector.voice_monitor.filter(|c| c.enabled),
            balance: raw
                .corrector
                .balance
                .map(|b| crate::domain::balance::Config::load(base, &b))
                .transpose()?
                .flatten(),
            instructions: combine(
                &shared,
                &read_prompt(base, &raw.corrector.instructions_file)?,
            ),
            audits: raw.corrector.audits,
            sliding_window_turns: raw.corrector.sliding_window_turns,
            verification: raw.corrector.verification,
        };
        let planner = raw
            .planner
            .filter(|p| p.enabled)
            .map(|p| {
                let unique: std::collections::BTreeSet<_> = p.characters.iter().collect();
                if unique.is_empty()
                    || unique.len() != p.characters.len()
                    || unique.iter().any(|c| c.trim().is_empty())
                {
                    return Err(Error::InvalidPromptConfig(
                        "planner.characters requires unique nonempty names".into(),
                    ));
                }
                Ok(PlannerPrompt {
                    instructions: combine(&shared, &read_prompt(base, &p.instructions_file)?),
                    characters: p.characters,
                })
            })
            .transpose()?;
        let drama_designer = raw
            .drama_designer
            .map(|d| -> Result<_> {
                let planner = planner.as_ref().ok_or_else(|| {
                    Error::InvalidPromptConfig("drama_designer requires planner".into())
                })?;
                let mut intervention = d.intervention.unwrap_or_default();
                if let Some(path) = &d.coupling_instructions_file {
                    intervention.activity_coupling.instructions = read_prompt(base, path)?;
                }
                let config = crate::domain::drama::DramaConfig {
                    characterizations: crate::domain::characterization::Config {
                        enabled: d.characterizations_enabled,
                        candidates: match &d.characterization_catalog_file {
                            Some(path) => serde_json::from_str(&read_prompt(base, path)?)?,
                            None if d.characterizations_enabled => return Err(Error::InvalidPromptConfig("enabled characterizations require characterization_catalog_file".into())),
                            None => vec![],
                        },
                    },
                    event_designer: crate::domain::drama::events::DesignerConfig {
                        opening_review_instructions: combine(
                            &shared,
                            &match &d.opening_review_instructions_file {
                                Some(path) => read_prompt(base, path)?,
                                None => d.event_designer.opening_review_instructions.clone(),
                            },
                        ),
                        opening_revision_instructions: match &d.opening_revision_instructions_file {
                            Some(path) => read_prompt(base, path)?,
                            None => d.event_designer.opening_revision_instructions.clone(),
                        },
                        instructions: combine(
                            &shared,
                            &match &d.event_instructions_file {
                                Some(path) => read_prompt(base, path)?,
                                None => d.event_designer.instructions.clone(),
                            },
                        ),
                        ..d.event_designer
                    },
                    intervention,
                    enabled: d.enabled,
                    facets: serde_json::from_str(&read_prompt(base, &d.catalog_file)?)?,
                    turn_pressure: d.turn_pressure,
                    minute_cap: d.minute_cap,
                    minutes_per_pressure: d.minutes_per_pressure,
                    probability_divisor: d.probability_divisor.unwrap_or(12.0),
                    history_window: d.history_window,
                    cast_weights: d.cast_weights,
                };
                config.validate(&planner.characters)?;
                Ok(config)
            })
            .transpose()?;
        if planner.is_some() && drama_designer.is_none() {
            return Err(Error::InvalidPromptConfig(
                "v16 planner requires drama_designer (use enabled=false to disable drama)".into(),
            ));
        }
        if let (Some(styles), Some(planner)) = (&writer.expression_styles, &planner) {
            styles.validate_actors(&planner.characters)?;
        }
        if writer.expression_styles.is_some() {
            corrector.instructions.push_str("\n\n表达签只是 Writer 的局部表达提示，不是世界事实、出场配额、情绪触发或人设响应义务。合理未使用表达签不要求返修；相容的短句、重复、幽默等表达变化不因不同于近期写法而自动视为 OOC。仍按完整人设、当前实际刺激、事实与玩家边界审校，不为兑现签恢复被 omit 的人物或创造表达落点。");
        }
        if drama_designer.is_some() {
            corrector.instructions.push_str("\n\nDrama 组合只是假设性的创作方向，不是世界事实、玩家承诺或人设响应义务。不为兑现侧面而创造事故、强迫误解、恢复被修掉的失真或补写未选人物的戏份。只按实际正文、历史和完整人设审校。Writer 合理改变自主活动时，以实际终稿为准，不因缺少后台抽签否认已发生的行动。");
            corrector.instructions.push_str("\n事件 opening、optional_setups、payoff_opening 均为创作提议，不是已经发生的事实。伏笔的 future_direction 不是保证发生的结果。正文未落实或因真实冲突放弃这些提议时，不要求恢复；方向槽位退出不取消已发生事件、愿望或承诺。只有终稿证据支持的事件和已建立细节才用于事实连续性核查。");
        }
        corrector
            .instructions
            .push_str(crate::components::review::inputs::INSTRUCTIONS);
        let config = Self {
            drama_designer,
            planner,
            writer,
            corrector,
        };
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<()> {
        if let Some(config) = &self.corrector.voice_monitor {
            config.validate()?;
        }
        require("writer.instructions", &self.writer.instructions)?;
        require("corrector.instructions", &self.corrector.instructions)?;
        require("corrector.verification", &self.corrector.verification)?;
        let mut names = std::collections::BTreeSet::new();
        if self.corrector.audits.iter().any(|a| !names.insert(&a.name)) {
            return Err(Error::InvalidPromptConfig("duplicate audit name".into()));
        }
        self.corrector.continuity()?;
        if self.corrector.voice_monitor.is_some()
            && self
                .corrector
                .audits
                .iter()
                .filter(|a| a.task == crate::components::review::client::AuditTask::Character)
                .count()
                != 1
        {
            return Err(Error::InvalidPromptConfig(
                "voice monitor requires exactly one character audit task".into(),
            ));
        }
        if self.corrector.sliding_window_turns == 0 {
            return Err(Error::InvalidPromptConfig(
                "corrector.sliding_window_turns must be greater than zero".into(),
            ));
        }
        for audit in &self.corrector.audits {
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

pub fn render_player_character(instructions: &str, player_character: &str) -> String {
    instructions.replace("{{PLAYER_CHARACTER}}", player_character.trim())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_character_guide_reaches_every_role() {
        let config = PromptConfig::load(Path::new("prompts.toml")).unwrap();
        assert_eq!(config.corrector.audits.len(), 6);
        assert!(config.writer.expression_styles.is_none());
        let voice = config.corrector.voice_monitor.as_ref().unwrap();
        assert_eq!(voice.window, 8);
        assert!((voice.rejection_step - 0.25).abs() < f64::EPSILON);
        assert!(
            config
                .planner
                .as_ref()
                .unwrap()
                .instructions
                .contains("Appraisal priors")
        );
        assert!(config.writer.instructions.contains("Appraisal priors"));
        assert!(config.corrector.instructions.contains("Appraisal priors"));
    }
    #[test]
    fn decoded_tasks_survive_prompt_reordering_and_duplicates_are_rejected() {
        let mut config = PromptConfig::load(Path::new("prompts.toml")).unwrap();
        config.corrector.audits.reverse();
        config.validate().unwrap();
        assert_eq!(
            config.corrector.continuity().unwrap().name,
            "continuity_reality"
        );
        config
            .corrector
            .audits
            .push(config.corrector.continuity().unwrap().clone());
        assert!(config.corrector.continuity().is_err());
        assert!(config.validate().is_err());
    }
    #[test]
    fn audit_task_is_required_and_names_do_not_select_semantics() {
        let missing = r#"name="stable_character"
question="check"
"#;
        assert!(toml::from_str::<AuditPrompt>(missing).is_err());
        let explicit = format!("{missing}task=\"general\"\n");
        let audit: AuditPrompt = toml::from_str(&explicit).unwrap();
        assert_eq!(
            audit.task,
            crate::components::review::client::AuditTask::General
        );
        let mut config = PromptConfig::load(Path::new("prompts.toml")).unwrap();
        for (index, audit) in config.corrector.audits.iter_mut().enumerate() {
            audit.name = format!("display-{index}");
        }
        config.validate().unwrap();
        assert!(
            config
                .corrector
                .continuity()
                .unwrap()
                .name
                .starts_with("display-")
        );
    }
    #[test]
    fn player_control_placeholders_are_rendered() {
        assert_eq!(
            render_player_character(
                "{{PLAYER_CHARACTER}} 是主控；不创建 {{PLAYER_CHARACTER}}：发言块。",
                "枫"
            ),
            "枫 是主控；不创建 枫：发言块。"
        );
    }
}
