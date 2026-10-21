//! Expression catalog file boundary.
use crate::config::{Error, Result};
use std::path::{Path, PathBuf};
pub fn load_expression(
    shared_path: &Path,
    character_paths: &[PathBuf],
) -> Result<crate::components::writing::expression::ExpressionConfig> {
    fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
        let text = crate::config::files::read(Path::new("."), path)?;
        serde_json::from_str(&text)
            .map_err(|error| Error::InvalidConfiguration(format!("{}: {error}", path.display())))
    }
    let shared = read(shared_path)?;
    let characters = character_paths
        .iter()
        .map(|path| read(path))
        .collect::<Result<Vec<_>>>()?;
    crate::components::writing::expression::ExpressionConfig::from_catalogs(shared, characters)
        .map_err(|error| {
            let paths = std::iter::once(shared_path)
                .chain(character_paths.iter().map(PathBuf::as_path))
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            Error::from(error).at_field(format!("expression catalogs [{paths}]"))
        })
}
