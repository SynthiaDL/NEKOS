//! File and path resolution for independently configured catalogs.
use super::{Error, Result};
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
    let text = std::fs::read_to_string(&path).map_err(|source| Error::ReadFile {
        path: path.clone(),
        source,
    })?;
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
pub fn load_expression(
    shared_path: &Path,
    character_paths: &[PathBuf],
) -> Result<crate::domain::expression::ExpressionConfig> {
    fn read(path: &Path) -> Result<crate::domain::expression::Catalog> {
        let text = std::fs::read_to_string(path).map_err(|source| Error::ReadFile {
            path: path.into(),
            source,
        })?;
        serde_json::from_str(&text)
            .map_err(|error| Error::InvalidConfiguration(format!("{}: {error}", path.display())))
    }
    let shared = read(shared_path)?;
    let characters = character_paths
        .iter()
        .map(|path| read(path))
        .collect::<Result<Vec<_>>>()?;
    crate::domain::expression::ExpressionConfig::from_catalogs(shared, characters).map_err(
        |error| {
            let paths = std::iter::once(shared_path)
                .chain(character_paths.iter().map(PathBuf::as_path))
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            Error::from(error).at_field(format!("expression catalogs [{paths}]"))
        },
    )
}
