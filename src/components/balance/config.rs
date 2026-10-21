//! Balance prompt and catalog file boundaries.
use crate::config::{Error, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BalanceSettings {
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

pub fn load_balance(
    base: &Path,
    raw: &BalanceSettings,
) -> Result<Option<crate::components::balance::policy::Config>> {
    if !raw.enabled {
        return Ok(None);
    }
    let path = base.join(&raw.catalog_file);
    let text = crate::config::files::read(Path::new("."), &path)?;
    let catalog = serde_json::from_str(&text)
        .map_err(|error| Error::InvalidConfiguration(format!("{}: {error}", path.display())))?;
    Ok(Some(
        crate::components::balance::policy::Config::from_catalog(
            &crate::components::balance::policy::Settings {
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
pub struct BalanceConfig {
    pub instructions: String,
    pub history_window: usize,
    pub policy: Option<crate::components::balance::policy::Config>,
}
impl BalanceConfig {
    pub fn validate(&self) -> Result<()> {
        if self.instructions.trim().is_empty() || self.history_window == 0 {
            return Err(Error::InvalidConfiguration(
                "balance requires instructions and positive history window".into(),
            ));
        }
        Ok(())
    }
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawBalanceRecognition {
    instructions_files: Vec<PathBuf>,
    history_window: usize,
}
impl RawBalanceRecognition {
    pub(crate) fn resolve(self, base: &Path, settings: &BalanceSettings) -> Result<BalanceConfig> {
        Ok(BalanceConfig {
            instructions: crate::components::prompt::instructions(base, &self.instructions_files)?,
            history_window: self.history_window,
            policy: load_balance(base, settings)?,
        })
    }
}
