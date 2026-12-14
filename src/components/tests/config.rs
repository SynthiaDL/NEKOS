//! Independent inputs for component tests. Only file-boundary cases need TOML.
use super::{
    context::{HistoryPolicy, PrefixScope},
    review::{
        AuditId,
        client::AuditTask,
        config::{
            AuditConfig, AuditWorldMode, CheckedReviewConfig, RepetitionConfig, ReviewConfig,
            ReviewConfigData, ReviewPrompts, SingleReviewConfig, file::ReviewConfigFile,
        },
    },
    writing::config::{
        CheckedWritingConfig, RevisionPrompts, WritingConfig, WritingConfigData,
        WritingStagePrompts,
    },
};
use std::path::Path;

pub(super) fn base() -> &'static Path {
    Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/config"
    ))
}

pub(super) fn source(name: &str) -> toml::Value {
    toml::from_str(&std::fs::read_to_string(base().join(name)).unwrap()).unwrap()
}

pub(super) fn load_review(value: &toml::Value) -> crate::config::Result<CheckedReviewConfig> {
    ReviewConfigFile::parse(&toml::to_string(value).unwrap())?.resolve(base())
}

fn writer(stage_prompts: WritingStagePrompts) -> CheckedWritingConfig {
    WritingConfig::new(WritingConfigData {
        instructions: "fixture writer".into(),
        history: HistoryPolicy::full(),
        turn_reminder: None,
        world_boundary: "fixture boundary".into(),
        stage_prompts,
    })
    .check()
    .unwrap()
}

pub(super) fn draft() -> CheckedWritingConfig {
    writer(WritingStagePrompts::Draft {
        task: "DRAFT_TASK".into(),
    })
}

pub(super) fn revision() -> CheckedWritingConfig {
    writer(WritingStagePrompts::Revision(RevisionPrompts {
        section_intro: "REVISION_INTRO".into(),
        continuation_intro: "CONTINUATION_INTRO".into(),
        rules: "REVISION_RULES".into(),
    }))
}

pub(super) fn review_prompts() -> ReviewPrompts {
    ReviewPrompts {
        world_header_note: "WORLD_NOTE".into(),
        continuity_timing_note: "TIMING_NOTE".into(),
        proposal_feedback_note: "PROPOSAL_NOTE".into(),
        verification_followup_intro: "FOLLOWUP_INTRO".into(),
        no_hard_requirements: "NO_REQUIREMENTS".into(),
        findings_intro: "FINDINGS_INTRO".into(),
        soft_adjustments_intro: "SOFT_ADJUSTMENTS".into(),
        writer_rejection_requirements_intro: "WRITER_REJECTION".into(),
        rejection_requirements_intro: "VERIFICATION_REJECTION".into(),
    }
}

pub(super) fn review() -> ReviewConfig {
    let stage = |task: &str| SingleReviewConfig {
        instructions: "review base".into(),
        task_instructions: task.into(),
        history: HistoryPolicy::full(),
        prefix_scope: PrefixScope::Shared("review_full".into()),
    };
    ReviewConfig::new(ReviewConfigData {
        prompts: review_prompts(),
        audits: [
            ("clock", AuditTask::Continuity),
            ("other", AuditTask::General),
        ]
        .into_iter()
        .map(|(id, task)| AuditConfig {
            id: AuditId::new(id).unwrap(),
            task,
            instructions: "review base".into(),
            task_instructions: id.into(),
            history: HistoryPolicy::full(),
            world: AuditWorldMode::Review,
            prefix_scope: PrefixScope::Shared("review_full".into()),
        })
        .collect(),
        verification: stage("verification"),
        revision_continuity: stage("continuity"),
        repetition: RepetitionConfig {
            enabled: true,
            actors: vec!["红豆".into()],
            history: HistoryPolicy::full(),
            instructions: "repetition".into(),
            finding_intro: "finding".into(),
            revision_guidance: "guidance".into(),
            recent_window: 8,
            focus_window: 4,
            replay_window: 16,
        },
        expression_tasks: vec![],
    })
}
