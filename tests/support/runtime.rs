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

    /// Preserve malformed-source errors before replacing host-dependent directories
    /// and provider CLI binaries so offline tests never depend on host CLIs.
    pub fn parse(&self, source: &str) -> nekos::config::Result<RuntimeConfigFile> {
        RuntimeConfigFile::parse(source)?;
        let mut file: toml::Value = toml::from_str(source)?;
        let fake_bin_dir = self.directory.path().join("bin");
        for (name, backend) in file["llm_backends"].as_table_mut().unwrap() {
            let bin_name = backend
                .get("bin")
                .and_then(toml::Value::as_str)
                .map(str::to_owned);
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
                if let Some(bin) = bin_name
                    && !bin.trim().is_empty()
                    && !Path::new(&bin).is_absolute()
                    && !bin.contains('/')
                    && !bin.contains('\\')
                {
                    std::fs::create_dir_all(&fake_bin_dir).unwrap();
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let target = fake_bin_dir.join(&bin);
                        if !target.exists() {
                            std::fs::write(&target, "#!/bin/sh\nexit 0\n").unwrap();
                            std::fs::set_permissions(
                                &target,
                                std::fs::Permissions::from_mode(0o700),
                            )
                            .unwrap();
                        }
                    }
                    #[cfg(windows)]
                    {
                        let file_name = if Path::new(&bin).extension().is_some() {
                            bin.clone()
                        } else {
                            format!("{bin}.cmd")
                        };
                        let target = fake_bin_dir.join(file_name);
                        if !target.exists() {
                            std::fs::write(&target, "@echo off\r\nexit /b 0\r\n").unwrap();
                        }
                    }
                    backend["bin"] = fake_bin_dir.join(bin).to_str().unwrap().into();
                }
            }
        }
        if let Some(libraries) = file
            .get_mut("adv")
            .and_then(|v| v.get_mut("direction"))
            .and_then(|v| v.get_mut("idle"))
            .and_then(|v| v.get_mut("libraries"))
            .and_then(toml::Value::as_table_mut)
        {
            for (pack, value) in libraries {
                if let Some(path) = value.as_str()
                    && !path.is_empty()
                    && !Path::new(path).is_absolute()
                {
                    *value = self
                        .directory
                        .path()
                        .join(format!("idle-{pack}"))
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
        parsed.resolve(path)
    }
}
