//! Voice prompt sources and frequency-monitor policy.
use crate::{
    components::prompt::instructions,
    config::{Result, files::read},
};
use serde::Deserialize;
use std::path::{Path, PathBuf};
#[derive(Debug, Clone)]
pub struct VoiceRecognitionConfig {
    pub instructions: String,
    pub question: String,
}
#[derive(Debug, Clone)]
pub struct VoiceConfig {
    pub recognition: VoiceRecognitionConfig,
    pub monitoring: Option<crate::components::voice::policy::Config>,
}
impl VoiceConfig {
    pub fn validate(&self) -> Result<()> {
        if let Some(config) = &self.monitoring {
            config.validate()?;
        }
        Ok(())
    }
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawVoice {
    instructions_files: Vec<PathBuf>,
    question_file: PathBuf,
}
impl RawVoice {
    pub(crate) fn resolve(self, base: &Path) -> Result<VoiceRecognitionConfig> {
        Ok(VoiceRecognitionConfig {
            instructions: instructions(base, &self.instructions_files)?,
            question: read(base, &self.question_file)?,
        })
    }
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawVoiceMonitor {
    enabled: bool,
    window: usize,
    rejection_step: f64,
}
impl RawVoiceMonitor {
    pub(crate) fn resolve(self) -> Option<crate::components::voice::policy::Config> {
        self.enabled
            .then_some(crate::components::voice::policy::Config {
                speech_window: self.window,
                rejection_step: self.rejection_step,
            })
    }
}
