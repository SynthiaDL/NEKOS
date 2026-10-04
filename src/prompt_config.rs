use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::{Error, Result};

#[derive(Debug, Clone)]
pub struct PromptConfig {
    pub drama_designer: Option<crate::drama::DramaConfig>,
    pub director: Option<DirectorPrompt>,
    pub writer: WriterPrompt,
    pub corrector: CorrectorPrompt,
}

#[derive(Debug, Clone)]
pub struct DirectorPrompt {
    pub instructions: String,
    pub activity_catalog: Option<crate::activities::ActivityCatalog>,
}

#[derive(Debug, Clone)]
pub struct WriterPrompt {
    pub instructions: String,
    pub options_enabled: bool,
    pub thinking_enabled: bool,
    pub revision_thought_signatures: bool,
}

#[derive(Debug, Clone)]
pub struct CorrectorPrompt {
    pub instructions: String,
    pub audits: Vec<AuditPrompt>,
    pub sliding_window_turns: usize,
    pub verification: String,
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
    drama_designer: Option<RawDrama>,
    version: u32,
    shared_instructions_file: PathBuf,
    writer: RawWriterPrompt,
    corrector: RawCorrectorPrompt,
    director: Option<RawDirectorPrompt>,
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawDrama {
    intervention: Option<crate::drama::InterventionConfig>,
    enabled: bool,
    catalog_file: PathBuf,
    turn_pressure: f64,
    minute_cap: f64,
    minutes_per_pressure: f64,
    probability_divisor: Option<f64>,
    max_probability: Option<f64>,
    history_window: usize,
    cast_weights: [u32; 3],
}

impl Default for RawDrama {
    fn default() -> Self {
        Self {
            intervention: None,
            enabled: true,
            catalog_file: PathBuf::new(),
            turn_pressure: 1.0,
            minute_cap: 30.0,
            minutes_per_pressure: 5.0,
            probability_divisor: None,
            max_probability: None,
            history_window: 8,
            cast_weights: [1, 2, 1],
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDirectorPrompt {
    #[serde(default = "default_true")]
    enabled: bool,
    instructions_file: PathBuf,
    activity_catalog_file: Option<PathBuf>,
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
    revision_thought_signatures: bool,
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

const REQUIRED_AUDITS: [&str; 6] = [
    "continuity_reality",
    "provenance_authority",
    "stable_character",
    "response_selection_drift",
    "conditional_performance",
    "interaction_continuity",
];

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
        if !matches!(raw.version, 5..=10) || (raw.version == 5 && raw.director.is_some()) {
            return Err(Error::InvalidPromptConfig(format!(
                "unsupported version {}; expected 5 (without director), 6 (legacy sequence), 7 (activities), 8 (drama designer), 9 (interventions), or 10 (background + independent drama)",
                raw.version
            )));
        }
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        let shared = read_prompt(base, &raw.shared_instructions_file)?;
        let writer = WriterPrompt {
            instructions: combine(&shared, &read_prompt(base, &raw.writer.instructions_file)?),
            options_enabled: raw.writer.options_enabled,
            thinking_enabled: raw.writer.thinking_enabled,
            revision_thought_signatures: raw.writer.revision_thought_signatures,
        };
        let mut corrector = CorrectorPrompt {
            instructions: combine(
                &shared,
                &read_prompt(base, &raw.corrector.instructions_file)?,
            ),
            audits: raw.corrector.audits,
            sliding_window_turns: raw.corrector.sliding_window_turns,
            verification: raw.corrector.verification,
        };
        let director = raw
            .director
            .filter(|d| d.enabled)
            .map(|d| {
                if (raw.version >= 7) != d.activity_catalog_file.is_some() {
                    return Err(Error::InvalidPromptConfig(
                        "v7-v10 require activity_catalog_file; older versions must omit it".into(),
                    ));
                }
                Ok::<_, Error>(DirectorPrompt {
                    instructions: combine(&shared, &read_prompt(base, &d.instructions_file)?),
                    activity_catalog: d
                        .activity_catalog_file
                        .map(|p| crate::activities::ActivityCatalog::load(&base.join(p)))
                        .transpose()?,
                })
            })
            .transpose()?;
        if (raw.version >= 8) != raw.drama_designer.is_some() {
            return Err(Error::InvalidPromptConfig(
                "v8-v10 require drama_designer; legacy versions must omit it".into(),
            ));
        }
        let drama_designer =
            raw.drama_designer
                .map(|d| -> Result<_> {
                    let catalog = director
                        .as_ref()
                        .and_then(|d| d.activity_catalog.as_ref())
                        .ok_or_else(|| {
                            Error::InvalidPromptConfig(
                                "drama_designer requires activity planner".into(),
                            )
                        })?;
                    let facets = serde_json::from_str(&read_prompt(base, &d.catalog_file)?)?;
                    let config =
                        crate::drama::DramaConfig {
                            intervention: if raw.version >= 9 {
                                let mut v = d.intervention.unwrap_or_default();
                                if raw.version == 10 {
                                    v.diversity.get_or_insert_with(Default::default);
                                } else if v.diversity.is_some() {
                                    return Err(Error::InvalidPromptConfig(
                                        "diversity/background requires v10".into(),
                                    ));
                                }
                                Some(v)
                            } else if d.intervention.is_some() {
                                return Err(Error::InvalidPromptConfig(
                                    "intervention requires v9".into(),
                                ));
                            } else {
                                None
                            },
                            enabled: d.enabled,
                            facets,
                            turn_pressure: d.turn_pressure,
                            minute_cap: d.minute_cap,
                            minutes_per_pressure: d.minutes_per_pressure,
                            probability_divisor: d
                                .probability_divisor
                                .unwrap_or(if raw.version >= 9 { 12.0 } else { 10.0 }),
                            max_probability: d.max_probability.unwrap_or(if raw.version >= 9 {
                                1.0
                            } else {
                                0.8
                            }),
                            history_window: d.history_window,
                            cast_weights: d.cast_weights,
                        };
                    config.validate(&catalog.characters)?;
                    Ok(config)
                })
                .transpose()?;
        if drama_designer.is_some() {
            corrector.instructions.push_str("\n\nDrama 组合只是假设性的创作方向，不是世界事实、玩家承诺或人设响应义务。不为兑现侧面而创造事故、强迫误解、恢复被修掉的失真或补写未选人物的戏份。只按实际正文、历史和完整人设审校。Writer 合理改变自主活动时，以实际终稿为准，不因缺少后台抽签否认已发生的行动。");
        }
        let config = Self {
            drama_designer,
            director,
            writer,
            corrector,
        };
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<()> {
        require("writer.instructions", &self.writer.instructions)?;
        require("corrector.instructions", &self.corrector.instructions)?;
        require("corrector.verification", &self.corrector.verification)?;
        let names = self
            .corrector
            .audits
            .iter()
            .map(|audit| audit.name.as_str())
            .collect::<Vec<_>>();
        if names != REQUIRED_AUDITS {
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
    use super::PromptConfig;
    use std::path::Path;

    #[test]
    fn bundled_config_has_six_audits() {
        let config = PromptConfig::load(Path::new("prompts.toml")).unwrap();
        assert_eq!(config.corrector.audits.len(), 6);
        assert!(
            config
                .director
                .as_ref()
                .unwrap()
                .instructions
                .contains("Appraisal priors")
        );
        assert!(config.writer.instructions.contains("Appraisal priors"));
        assert!(config.corrector.instructions.contains("Appraisal priors"));
    }

    #[test]
    fn legacy_v5_config_keeps_director_disabled() {
        let temp = tempfile::tempdir().unwrap();
        let root = std::env::current_dir().unwrap();
        let source = std::fs::read_to_string("prompts-v8.toml").unwrap();
        let source = source.replacen("version = 8", "version = 5", 1);
        let start = source.find("[director]").unwrap();
        let end = source.find("[writer]").unwrap();
        let source = format!("{}{}", &source[..start], &source[end..]);
        let source = source.replace("\"prompts/", &format!("\"{}/prompts/", root.display()));
        let path = temp.path().join("prompts.toml");
        std::fs::write(&path, source).unwrap();
        assert!(PromptConfig::load(&path).unwrap().director.is_none());
    }
    #[test]
    fn player_control_placeholders_are_rendered() {
        let rendered = super::render_player_character(
            "{{PLAYER_CHARACTER}} 是主控；不创建 {{PLAYER_CHARACTER}}：发言块。",
            "枫",
        );
        assert_eq!(rendered, "枫 是主控；不创建 枫：发言块。");
        assert!(!rendered.contains("PLAYER_CHARACTER"));
    }

    #[test]
    fn version_four_is_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("prompts.toml");
        std::fs::write(
            &path,
            "version = 4\nshared_instructions_file = 'shared.md'\n\n[writer]\ninstructions_file = 'writer.md'\n\n[corrector]\ninstructions_file = 'corrector.md'\naudits = []\nverification = 'verify'\n",
        )
        .unwrap();
        assert!(
            PromptConfig::load(&path)
                .unwrap_err()
                .to_string()
                .contains("expected 5")
        );
    }
}
