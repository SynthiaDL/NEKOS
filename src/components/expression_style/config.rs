//! ExpressionStyle prompt sources and frequency-monitor policy.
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
    pub recognition: ExpressionStyleRecognitionConfig,
    pub monitoring: Option<crate::components::expression_style::policy::Config>,
}
impl ExpressionStyleConfig {
    pub fn validate(&self) -> Result<()> {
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
    window: usize,
    rejection_step: f64,
}
impl RawExpressionStyleMonitor {
    pub(crate) fn resolve(self) -> Option<crate::components::expression_style::policy::Config> {
        self.enabled
            .then_some(crate::components::expression_style::policy::Config {
                speech_window: self.window,
                rejection_step: self.rejection_step,
            })
    }
}
