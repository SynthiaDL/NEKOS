//! `ExpressionFrequency` prompt and catalog file boundaries.
use crate::config::{Error, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpressionFrequencySettings {
    pub enabled: bool,
    /// Per-speaker window of recent labeled speech blocks.
    pub window: usize,
    /// Below this many blocks of a speaker, her frequency is not judged.
    pub min_window: usize,
    /// All-speaker window for categories with a `total_limit`.
    pub total_window: usize,
    pub rejection_step: f64,
    /// Committed turns looked back for windows and absences; unlabeled ones are recognized.
    pub horizon_turns: usize,
    pub catalog_file: PathBuf,
}

pub fn load_expression_frequency(
    base: &Path,
    raw: &ExpressionFrequencySettings,
) -> Result<Option<crate::components::expression_frequency::policy::Config>> {
    if !raw.enabled {
        return Ok(None);
    }
    let path = base.join(&raw.catalog_file);
    let text = crate::config::files::read(Path::new("."), &path)?;
    let catalog = serde_json::from_str(&text)
        .map_err(|error| Error::InvalidConfiguration(format!("{}: {error}", path.display())))?;
    Ok(Some(
        crate::components::expression_frequency::policy::Config::from_catalog(
            &crate::components::expression_frequency::policy::Settings {
                speaker_speech_window: raw.window,
                minimum_speech_samples: raw.min_window,
                total_speech_window: raw.total_window,
                rejection_step: raw.rejection_step,
                horizon_turns: raw.horizon_turns,
            },
            catalog,
        )
        .map_err(|error| Error::from(error).at_file(&path))?,
    ))
}

#[derive(Debug, Clone)]
pub struct ExpressionFrequencyConfig {
    pub writer_model: String,
    pub instructions: String,
    pub history_window: usize,
    pub policy: Option<crate::components::expression_frequency::policy::Config>,
}
impl ExpressionFrequencyConfig {
    pub fn validate_writer(&self, model: &str) -> Result<()> {
        if self.writer_model != model {
            return Err(crate::config::Error::InvalidConfiguration(format!(
                "expression_frequency.writer_model {:?} does not match draft model {model:?}",
                self.writer_model
            )));
        }
        Ok(())
    }
    pub fn validate(&self) -> Result<()> {
        if self.writer_model.trim().is_empty()
            || self.instructions.trim().is_empty()
            || self.history_window == 0
        {
            return Err(Error::InvalidConfiguration(
                "expression_frequency requires instructions and positive history window".into(),
            ));
        }
        Ok(())
    }
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawExpressionFrequencyRecognition {
    instructions_files: Vec<PathBuf>,
    history_window: usize,
}
impl RawExpressionFrequencyRecognition {
    pub(crate) fn resolve(
        self,
        base: &Path,
        settings: &RawExpressionFrequency,
    ) -> Result<ExpressionFrequencyConfig> {
        Ok(ExpressionFrequencyConfig {
            writer_model: settings.writer_model.clone(),
            instructions: crate::components::prompt::instructions(base, &self.instructions_files)?,
            history_window: self.history_window,
            policy: settings.resolve(base)?,
        })
    }
}

/// Explicit full policy selection for this function, independent of style monitoring.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawExpressionFrequency {
    enabled: bool,
    writer_model: String,
    ruleset_file: PathBuf,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleSet {
    window: usize,
    min_window: usize,
    total_window: usize,
    rejection_step: f64,
    horizon_turns: usize,
    catalog_file: PathBuf,
}
impl RawExpressionFrequency {
    fn resolve(
        &self,
        base: &Path,
    ) -> Result<Option<crate::components::expression_frequency::policy::Config>> {
        let path = base.join(&self.ruleset_file);
        let source = crate::config::files::read(Path::new("."), &path)?;
        let rules: RuleSet = crate::config::files::parse(&source).map_err(|e| e.at_file(&path))?;
        // Validate the complete selected policy even when explicitly disabled.
        let policy = load_expression_frequency(
            path.parent().unwrap_or(base),
            &ExpressionFrequencySettings {
                enabled: true,
                window: rules.window,
                min_window: rules.min_window,
                total_window: rules.total_window,
                rejection_step: rules.rejection_step,
                horizon_turns: rules.horizon_turns,
                catalog_file: rules.catalog_file,
            },
        )?;
        Ok(if self.enabled { policy } else { None })
    }
}
