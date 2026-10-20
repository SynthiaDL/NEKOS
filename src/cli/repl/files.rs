//! Local scene discovery and export file effects.
use nekos::{Result, domain::scene::SceneFile, repository::Repository};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

pub(super) async fn export_session(
    storage: &nekos::storage::Storage,
    session_id: &str,
    path: &Path,
) -> Result<usize> {
    let transcript = Repository::new(storage).transcript(session_id).await?;
    let markdown = super::output::export_markdown(session_id, &transcript)?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(&markdown)?;
    Ok(transcript.len())
}

pub(super) fn scene_files(directory: &Path) -> Result<Vec<PathBuf>> {
    if !directory.exists() {
        return Ok(Vec::new());
    }
    let mut paths = std::fs::read_dir(directory)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "toml")
        })
        .collect::<Vec<_>>();
    paths.sort();
    Ok(paths)
}

pub(super) fn find_scene_file(
    directory: &Path,
    scene_id: &str,
) -> Result<Option<(PathBuf, SceneFile)>> {
    for path in scene_files(directory)? {
        if let Ok(scene) = SceneFile::load(&path)
            && scene.id == scene_id
        {
            return Ok(Some((path, scene)));
        }
    }
    Ok(None)
}
