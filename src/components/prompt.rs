//! Text rendering helpers for model requests.
pub fn render_player_character(instructions: &str, player_character: &str) -> String {
    instructions.replace("{{PLAYER_CHARACTER}}", player_character.trim())
}

/// Compose exactly the instruction sources explicitly selected by one function.
pub(crate) fn instructions(
    base: &std::path::Path,
    paths: &[std::path::PathBuf],
) -> crate::config::Result<String> {
    if paths.is_empty() {
        return Err(crate::config::Error::InvalidConfiguration(
            "instructions_files must not be empty".into(),
        ));
    }
    Ok(paths
        .iter()
        .map(|path| crate::config::files::read(base, path))
        .collect::<crate::config::Result<Vec<_>>>()?
        .join("\n\n"))
}
