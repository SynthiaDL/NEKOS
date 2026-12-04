//! Review, verification, repetition and expression-task configuration loading.
use super::{
    AuditConfig, AuditWorldMode, CheckedReviewConfig, HistoryPolicy, PrefixScope, ReviewConfig,
    ReviewPrompts, SingleReviewConfig,
};
use crate::components::{
    expression_tasks::config::RawTask,
    review::{AuditId, client::AuditTask},
};
use crate::{
    components::prompt::instructions,
    config::{Error, Result, files},
};

use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const REVIEW_CONFIG_VERSION: u32 = 10;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawReviewPrompts {
    world_header_note: String,
    continuity_timing_note: String,
    proposal_feedback_note: String,
    verification_followup_intro: String,
    no_hard_requirements: String,
    findings_intro: String,
    soft_adjustments_intro: String,
    rejection_requirements_intro: String,
}

impl RawReviewPrompts {
    fn into_prompts(self) -> ReviewPrompts {
        ReviewPrompts {
            world_header_note: self.world_header_note,
            continuity_timing_note: self.continuity_timing_note,
            proposal_feedback_note: self.proposal_feedback_note,
            verification_followup_intro: self.verification_followup_intro,
            no_hard_requirements: self.no_hard_requirements,
            findings_intro: self.findings_intro,
            soft_adjustments_intro: self.soft_adjustments_intro,
            rejection_requirements_intro: self.rejection_requirements_intro,
        }
    }

    fn load(base: &Path, path: &Path) -> Result<ReviewPrompts> {
        let full_path = base.join(path);
        let source = files::read_path(&full_path)?;
        let raw: Self = serde_json::from_str(&source)
            .map_err(|error| Error::Json(error).at_file(&full_path))?;
        Ok(raw.into_prompts())
    }
}

#[cfg(test)]
pub(crate) fn tracked_prompts() -> ReviewPrompts {
    let raw: RawReviewPrompts =
        serde_json::from_str(include_str!("../../../../prompts/review/runtime-prompts.json"))
            .expect("tracked review runtime-prompts.json is valid");
    raw.into_prompts()
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAudit {
    id: AuditId,
    task: AuditTask,
    instructions_files: Vec<PathBuf>,
    task_instructions_files: Vec<PathBuf>,
    history: HistoryPolicy,
    world: AuditWorldMode,
    prefix_scope: PrefixScope,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSingleReview {
    instructions_files: Vec<PathBuf>,
    task_instructions_files: Vec<PathBuf>,
    history: HistoryPolicy,
    prefix_scope: PrefixScope,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewConfigFile {
    version: u32,
    prompts_file: PathBuf,
    repetition: RawRepetition,
    expression_tasks: Vec<RawTask>,
    audits: Vec<RawAudit>,
    verification: RawSingleReview,
    revision_continuity: RawSingleReview,
}

fn optional_instructions(base: &Path, files: &[PathBuf]) -> Result<String> {
    if files.is_empty() {
        return Ok(String::new());
    }
    instructions(base, files)
}

fn audit(base: &Path, r: RawAudit) -> Result<AuditConfig> {
    Ok(AuditConfig {
        id: r.id,
        task: r.task,
        instructions: instructions(base, &r.instructions_files)?,
        task_instructions: optional_instructions(base, &r.task_instructions_files)?,
        history: r.history,
        world: r.world,
        prefix_scope: r.prefix_scope,
    })
}

fn single_review(base: &Path, r: &RawSingleReview) -> Result<SingleReviewConfig> {
    Ok(SingleReviewConfig {
        instructions: instructions(base, &r.instructions_files)?,
        task_instructions: optional_instructions(base, &r.task_instructions_files)?,
        history: r.history,
        prefix_scope: r.prefix_scope.clone(),
    })
}

impl ReviewConfigFile {
    pub fn parse(source: &str) -> Result<Self> {
        let file: Self = files::parse(source)?;
        if file.version != REVIEW_CONFIG_VERSION {
            return Err(Error::InvalidConfiguration(format!(
                "unsupported review config version {}; only v{REVIEW_CONFIG_VERSION} is supported",
                file.version
            )));
        }
        Ok(file)
    }
    pub fn load(path: &Path) -> Result<Self> {
        let source = files::read_path(path).map_err(|error| error.at_file(path))?;
        Self::parse(&source).map_err(|error| error.at_file(path))
    }
    pub fn resolve(self, base: &Path) -> Result<CheckedReviewConfig> {
        let c = self;
        let config = ReviewConfig::new(super::ReviewConfigData {
            prompts: RawReviewPrompts::load(base, &c.prompts_file)?,
            repetition: c.repetition.resolve(base)?,
            expression_tasks: c
                .expression_tasks
                .into_iter()
                .map(|task| task.resolve(base))
                .collect::<Result<_>>()?,
            audits: c
                .audits
                .into_iter()
                .map(|a| audit(base, a))
                .collect::<Result<_>>()?,
            verification: single_review(base, &c.verification)?,
            revision_continuity: single_review(base, &c.revision_continuity)?,
        });
        config.check()
    }
}

pub fn load_review_config(path: &Path) -> Result<CheckedReviewConfig> {
    ReviewConfigFile::load(path)?
        .resolve(path.parent().unwrap_or_else(|| Path::new(".")))
        .map_err(|error| error.at_file(path))
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRepetition {
    enabled: bool,
    actors: Vec<String>,
    history: HistoryPolicy,
    instructions_files: Vec<PathBuf>,
    finding_intro_file: PathBuf,
    revision_guidance_file: PathBuf,
    recent_window: usize,
    focus_window: usize,
    replay_window: usize,
}

impl RawRepetition {
    fn resolve(self, base: &Path) -> Result<super::super::repetition::RepetitionConfig> {
        let (instructions, finding_intro, revision_guidance) = if self.enabled {
            (
                instructions(base, &self.instructions_files)?,
                files::read(base, &self.finding_intro_file)?
                    .trim()
                    .to_owned(),
                files::read(base, &self.revision_guidance_file)?,
            )
        } else {
            (String::new(), String::new(), String::new())
        };
        Ok(super::super::repetition::RepetitionConfig {
            enabled: self.enabled,
            actors: self.actors,
            history: self.history,
            instructions,
            finding_intro,
            revision_guidance,
            recent_window: self.recent_window,
            focus_window: self.focus_window,
            replay_window: self.replay_window,
        })
    }
}
