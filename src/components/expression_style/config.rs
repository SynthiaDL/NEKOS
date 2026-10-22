//! `ExpressionStyle` prompt sources and frequency-monitor policy.
use crate::{
    components::prompt::instructions,
    config::{Result, files::read},
};
use serde::Deserialize;
use std::path::{Path, PathBuf};
#[derive(Debug, Clone)]
pub struct ExpressionStyleRecognitionConfig {
    pub instructions: String,
    pub question: String,
}
#[derive(Debug, Clone)]
pub struct ExpressionStyleConfig {
    pub writer_model: String,
    pub recognition: ExpressionStyleRecognitionConfig,
    pub monitoring: Option<crate::components::expression_style::policy::Config>,
}
impl ExpressionStyleConfig {
    pub fn validate_writer(&self, model: &str) -> Result<()> {
        if self.writer_model != model {
            return Err(crate::config::Error::InvalidConfiguration(format!(
                "expression_style.writer_model {:?} does not match draft model {model:?}",
                self.writer_model
            )));
        }
        Ok(())
    }
    pub fn validate(&self) -> Result<()> {
        if self.writer_model.trim().is_empty()
            || self.recognition.instructions.trim().is_empty()
            || self.recognition.question.trim().is_empty()
        {
            return Err(crate::config::Error::InvalidConfiguration(
                "expression_style requires writer_model, instructions and question".into(),
            ));
        }
        if let Some(config) = &self.monitoring {
            config.validate()?;
        }
        Ok(())
    }
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawExpressionStyle {
    instructions_files: Vec<PathBuf>,
    question_file: PathBuf,
}
impl RawExpressionStyle {
    pub(crate) fn resolve(self, base: &Path) -> Result<ExpressionStyleRecognitionConfig> {
        Ok(ExpressionStyleRecognitionConfig {
            instructions: instructions(base, &self.instructions_files)?,
            question: read(base, &self.question_file)?,
        })
    }
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawExpressionStyleMonitor {
    enabled: bool,
    pub(crate) writer_model: String,
    ruleset_file: PathBuf,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleSet {
    window: usize,
    rejection_step: f64,
    catalog_file: PathBuf,
}
impl RawExpressionStyleMonitor {
    pub(crate) fn resolve(
        self,
        base: &Path,
    ) -> Result<Option<crate::components::expression_style::policy::Config>> {
        let path = base.join(&self.ruleset_file);
        let source = read(Path::new("."), &path)?;
        let rules: RuleSet = crate::config::files::parse(&source).map_err(|e| e.at_file(&path))?;
        let catalog_path = path.parent().unwrap_or(base).join(&rules.catalog_file);
        let catalog = serde_json::from_str(&read(Path::new("."), &catalog_path)?).map_err(|e| {
            crate::config::Error::InvalidConfiguration(format!("{}: {e}", catalog_path.display()))
        })?;
        let config = crate::components::expression_style::policy::Config {
            speech_window: rules.window,
            rejection_step: rules.rejection_step,
            catalog,
        };
        config
            .validate()
            .map_err(|e| crate::config::Error::from(e).at_file(&path))?;
        Ok(self.enabled.then_some(config))
    }
}
