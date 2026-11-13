//! Local scene discovery, Markdown export formatting and file effects.
use anyhow::Context as _;
use nekos::Result;
use nekos::components::context::TranscriptTurn;
use nekos::components::context::persistence as context_storage;
use nekos::components::scenes::SceneFile;
use std::{
    io::Write,
    path::{Path, PathBuf},
};

pub(super) async fn export_session(
    storage: &nekos::storage::Storage,
    session_id: &str,
    path: &Path,
    force: bool,
) -> Result<usize> {
    let transcript = context_storage::transcript(storage, session_id).await?;
    let markdown = export_markdown(session_id, &transcript)?;
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || -> Result<()> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("创建导出目录 {} 失败", parent.display()))?;
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true);
        if force {
            options.create(true).truncate(true);
        } else {
            options.create_new(true);
        }
        let mut file = options
            .open(&path)
            .with_context(|| format!("创建导出文件 {} 失败", path.display()))?;
        file.write_all(&markdown)
            .with_context(|| format!("写入导出文件 {} 失败", path.display()))?;
        Ok(())
    })
    .await??;
    Ok(transcript.len())
}

fn export_markdown(session_id: &str, transcript: &[TranscriptTurn]) -> Result<Vec<u8>> {
    let mut markdown = Vec::new();
    writeln!(markdown, "# NEKOS session {session_id}\n")?;
    writeln!(markdown, "Turns: {}\n", transcript.len())?;
    for entry in transcript {
        writeln!(markdown, "## Turn {}\n", entry.turn.turn_sequence)?;
        writeln!(markdown, "Time: {}\n", entry.turn.end_time)?;
        writeln!(markdown, "### Player input\n")?;
        if entry.turn.user_input.is_empty() {
            writeln!(markdown, "(continue)\n")?;
        } else {
            writeln!(markdown, "{}\n", entry.turn.user_input)?;
        }
        writeln!(markdown, "### Narrative\n\n{}\n", entry.narrative)?;
    }
    Ok(markdown)
}

pub(super) struct SceneWarning {
    pub path: PathBuf,
    pub error: anyhow::Error,
}
pub(super) struct SceneScan {
    pub files: Vec<(PathBuf, SceneFile)>,
    pub warnings: Vec<SceneWarning>,
}

pub(super) async fn scan_scenes(directory: &Path) -> Result<SceneScan> {
    let directory = directory.to_owned();
    tokio::task::spawn_blocking(move || {
        let entries = std::fs::read_dir(&directory)
            .with_context(|| format!("读取场景目录 {} 失败", directory.display()))?;
        Ok(scan_paths(
            &directory,
            entries.map(|entry| entry.map(|entry| entry.path())),
        ))
    })
    .await?
}

fn scan_paths(
    directory: &Path,
    entries: impl Iterator<Item = std::io::Result<PathBuf>>,
) -> SceneScan {
    let mut scan = SceneScan {
        files: Vec::new(),
        warnings: Vec::new(),
    };
    let mut paths = Vec::new();
    for entry in entries {
        match entry {
            Ok(path)
                if path
                    .extension()
                    .is_some_and(|extension| extension == "toml") =>
            {
                paths.push(path);
            }
            Ok(_) => {}
            Err(error) => scan.warnings.push(SceneWarning {
                path: directory.into(),
                error: error.into(),
            }),
        }
    }
    paths.sort();
    // Scan every file, including files after a requested ID, so unrelated invalid
    // files remain visible without preventing a valid scene from being selected.
    for path in paths {
        match SceneFile::load(&path) {
            Ok(scene) => scan.files.push((path, scene)),
            Err(error) => scan.warnings.push(SceneWarning {
                path,
                error: error.into(),
            }),
        }
    }
    scan
}

pub(super) async fn load_scene(path: PathBuf) -> Result<SceneFile> {
    tokio::task::spawn_blocking(move || {
        SceneFile::load(&path).with_context(|| format!("加载场景文件 {} 失败", path.display()))
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn invalid_files_are_reported_without_hiding_valid_scenes() {
        let directory = tempfile::tempdir().unwrap();
        let bundled = scan_scenes(Path::new("scenes")).await.unwrap();
        let (source, expected) = &bundled.files[0];
        std::fs::copy(source, directory.path().join("a-valid.toml")).unwrap();
        std::fs::write(directory.path().join("z-broken.toml"), "invalid = [").unwrap();
        std::fs::write(directory.path().join("ignored.txt"), "not a scene").unwrap();
        let scan = scan_scenes(directory.path()).await.unwrap();
        assert_eq!(scan.files.len(), 1);
        assert_eq!(&scan.files[0].1, expected);
        assert_eq!(scan.warnings.len(), 1);
        assert_eq!(
            scan.warnings[0].path,
            directory.path().join("z-broken.toml")
        );
        let error = scan_scenes(&directory.path().join("a-valid.toml"))
            .await
            .err()
            .unwrap();
        assert!(format!("{error:#}").contains("a-valid.toml"));
    }

    #[test]
    fn failed_directory_entries_are_reported_and_scanning_continues() {
        let source = std::fs::read_dir("scenes")
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "toml")
            })
            .unwrap();
        let scan = scan_paths(
            Path::new("scenes"),
            [
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "unreadable entry",
                )),
                Ok(source),
            ]
            .into_iter(),
        );
        assert_eq!(scan.files.len(), 1);
        assert_eq!(scan.warnings.len(), 1);
        assert!(format!("{:#}", scan.warnings[0].error).contains("unreadable entry"));
    }
}
