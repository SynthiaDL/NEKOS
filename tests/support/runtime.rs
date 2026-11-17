//! Owned, test-only isolation of environment-dependent CLI directories.

use std::path::Path;

use nekos::config::{RuntimeConfigFile, StartupConfig};

pub struct RuntimeFixture {
    directory: tempfile::TempDir,
}

impl RuntimeFixture {
    // Shared helper is also compiled by tests that only use CLI transport fixtures.
    #[allow(dead_code)]
    pub fn new() -> Self {
        Self {
            directory: tempfile::tempdir().unwrap(),
        }
    }

    /// Preserve malformed-source errors before replacing the host-dependent directories.
    pub fn parse(&self, source: &str) -> nekos::config::Result<RuntimeConfigFile> {
        RuntimeConfigFile::parse(source)?;
        let mut file: toml::Value = toml::from_str(source)?;
        for (name, backend) in file["llm_backends"].as_table_mut().unwrap() {
            if let Some(environment) = backend.get_mut("environment") {
                for (field, prefix) in [("profile_dir", "profile"), ("work_dir", "work")] {
                    environment[field] = self
                        .directory
                        .path()
                        .join(format!("{prefix}-{name}"))
                        .to_str()
                        .unwrap()
                        .into();
                }
            }
        }
        RuntimeConfigFile::parse(&toml::to_string(&file).unwrap())
    }

    #[allow(dead_code)]
    pub fn load(&self, path: &Path) -> nekos::config::Result<StartupConfig> {
        let parsed = self
            .parse(&nekos::config::files::read_path(path)?)
            .map_err(|source| nekos::config::Error::AtFile {
                path: path.to_path_buf(),
                source: Box::new(source),
            })?;
        parsed.resolve(path, |name| std::env::var(name).ok())
    }
}
