//! Balance catalog file boundary.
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
) -> Result<Option<crate::domain::balance::Config>> {
    if !raw.enabled {
        return Ok(None);
    }
    let path = base.join(&raw.catalog_file);
    let text = crate::config::files::read(Path::new("."), &path)?;
    let catalog = serde_json::from_str(&text)
        .map_err(|error| Error::InvalidConfiguration(format!("{}: {error}", path.display())))?;
    Ok(Some(
        crate::domain::balance::Config::from_catalog(
            &crate::domain::balance::Settings {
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
