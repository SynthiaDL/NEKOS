//! Writer prompt and generation policies.
pub mod file;
pub use file::WRITING_CONFIG_VERSION;
use crate::{
    components::context::HistoryPolicy,
    config::{Error, Result},
};
use nekos_contracts::state::Unchecked;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionPrompts {
    pub section_intro: String,
    pub continuation_intro: String,
    pub rules: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WritingStagePrompts {
    Draft { task: String },
    Revision(RevisionPrompts),
}

#[derive(Debug, Clone)]
pub struct WritingConfigData {
    pub instructions: String,
    pub history: HistoryPolicy,
    pub turn_reminder: Option<String>,
    pub world_boundary: String,
    pub stage_prompts: WritingStagePrompts,
}

impl WritingConfigData {
    pub fn draft_task(&self) -> Option<&str> {
        match &self.stage_prompts {
            WritingStagePrompts::Draft { task } => Some(task.as_str()),
            WritingStagePrompts::Revision(_) => None,
        }
    }

    pub fn revision_prompts(&self) -> Option<&RevisionPrompts> {
        match &self.stage_prompts {
            WritingStagePrompts::Draft { .. } => None,
            WritingStagePrompts::Revision(prompts) => Some(prompts),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfigChecked {
    _private: (),
}

/// Writer settings with typestate tracking component-owned invariant validation.
/// The inner settings are readable once checked, and cannot be changed without checking again.
///
/// ```compile_fail
/// use nekos::components::writing::config::CheckedWritingConfig;
/// fn change_checked(config: &mut CheckedWritingConfig) {
///     config.instructions.clear();
/// }
/// ```
#[derive(Debug, Clone)]
pub struct WritingConfig<State = Unchecked> {
    data: WritingConfigData,
    _state: State,
}

pub type CheckedWritingConfig = WritingConfig<ConfigChecked>;

impl WritingConfig {
    pub fn new(data: WritingConfigData) -> Self {
        Self {
            data,
            _state: Unchecked,
        }
    }

    fn validate(&self) -> Result<()> {
        if self.data.instructions.trim().is_empty() {
            return Err(Error::InvalidConfiguration(
                "writer instructions must not be empty".into(),
            ));
        }
        if let Some(reminder) = &self.data.turn_reminder
            && reminder.trim().is_empty()
        {
            return Err(Error::InvalidConfiguration(
                "writer turn reminder must not be empty".into(),
            ));
        }
        if self.data.world_boundary.trim().is_empty() {
            return Err(Error::InvalidConfiguration(
                "writer world boundary must not be empty".into(),
            ));
        }
        match &self.data.stage_prompts {
            WritingStagePrompts::Draft { task } => {
                if task.trim().is_empty() {
                    return Err(Error::InvalidConfiguration(
                        "writer draft task must not be empty".into(),
                    ));
                }
            }
            WritingStagePrompts::Revision(prompts) => {
                if prompts.section_intro.trim().is_empty() {
                    return Err(Error::InvalidConfiguration(
                        "writer revision section_intro must not be empty".into(),
                    ));
                }
                if prompts.continuation_intro.trim().is_empty() {
                    return Err(Error::InvalidConfiguration(
                        "writer revision continuation_intro must not be empty".into(),
                    ));
                }
                if prompts.rules.trim().is_empty() {
                    return Err(Error::InvalidConfiguration(
                        "writer revision rules must not be empty".into(),
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn check(self) -> Result<CheckedWritingConfig> {
        self.validate()?;
        Ok(WritingConfig {
            data: self.data,
            _state: ConfigChecked { _private: () },
        })
    }
}

impl std::ops::Deref for WritingConfig {
    type Target = WritingConfigData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl std::ops::DerefMut for WritingConfig {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.data
    }
}

impl std::ops::Deref for WritingConfig<ConfigChecked> {
    type Target = WritingConfigData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl WritingConfig<ConfigChecked> {
    pub fn into_unchecked(self) -> WritingConfig {
        WritingConfig {
            data: self.data,
            _state: Unchecked,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removed_expression_draw_configuration_is_rejected() {
        let source = format!(
            "{}\n[draft.expression_styles]\nenabled = false\nshared_catalog_file = \"missing.json\"\ncharacter_catalog_files = []\n",
            include_str!("../../../../writing.toml")
        );
        let error = file::WritingConfigFile::parse(&source).err().unwrap();
        assert!(error.to_string().contains("expression_styles"));
    }

    #[test]
    fn changing_checked_instructions_requires_validation_again() {
        let checked = file::WritingConfigFile::parse(include_str!("../../../../writing.toml"))
            .unwrap()
            .draft(std::path::Path::new("."))
            .unwrap();
        let mut raw = checked.into_unchecked();
        raw.instructions = " \t\n".into();
        assert!(raw.check().is_err());
    }

    #[test]
    fn tracked_writing_toml_v6_validates_history_policy_and_rejects_old_or_invalid() {
        let tracked = include_str!("../../../../writing.toml");
        let parsed = file::WritingConfigFile::parse(tracked).unwrap();
        let draft = parsed.draft(std::path::Path::new(".")).unwrap();
        let revision = parsed.revision(std::path::Path::new(".")).unwrap();
        assert_eq!(draft.history, HistoryPolicy::full());
        assert_eq!(revision.history, HistoryPolicy::full());
        assert_eq!(
            draft.world_boundary,
            "未选人物仍可参与。后台变化已发生，仅可感知部分能进入正文；不重新表演离屏经过。先承接玩家，不代替玩家决定。不捏造未确立事实，冲突时事实与玩家边界优先。没有背景更新不表示人物冻结。创作方向结束不取消事实与承诺。"
        );
        assert_eq!(revision.world_boundary, draft.world_boundary);
        assert_eq!(draft.draft_task(), Some("依系统指令生成下一互动拍。"));
        assert!(draft.revision_prompts().is_none());
        assert!(revision.draft_task().is_none());
        let rev_prompts = revision.revision_prompts().unwrap();
        assert_eq!(
            rev_prompts.section_intro,
            "下面是待修订稿和必须执行的修复说明。执行范围受控的返修："
        );
        assert_eq!(
            rev_prompts.continuation_intro,
            "针对你上一轮刚输出的待修订稿，按下方修复说明执行范围受控的返修："
        );
        assert!(rev_prompts.rules.starts_with("解决修复说明指出的问题"));
        assert!(rev_prompts.rules.ends_with("返回连贯自然的完整修订结果。"));

        for stale in [4, 5] {
            let old_version = tracked.replace("version = 6", &format!("version = {stale}"));
            let err = file::WritingConfigFile::parse(&old_version).err().unwrap();
            assert!(
                err.to_string()
                    .contains("unsupported writing config version")
            );
        }

        for section in ["[draft]\n", "[revision]\n"] {
            for removed_key in [
                "thinking_enabled = true\n",
                "retain_attempt_thought_signatures = true\n",
            ] {
                let with_removed =
                    tracked.replacen(section, &format!("{section}{removed_key}"), 1);
                let err = file::WritingConfigFile::parse(&with_removed).err().unwrap();
                let key_name = removed_key.split(" =").next().unwrap();
                assert!(
                    err.to_string().contains(key_name),
                    "expected rejection for {section}{removed_key}: {err}"
                );
            }
        }

        let missing_history = tracked.replacen("history = \"full\"\n", "", 1);
        assert!(file::WritingConfigFile::parse(&missing_history).is_err());

        for required_line in [
            "world_boundary_file = \"prompts/writing/world-boundary.md\"\n",
            "draft_task_file = \"prompts/writing/draft-task.md\"\n",
            "revision_prompts_file = \"prompts/writing/revision-prompts.json\"\n",
        ] {
            let missing = tracked.replacen(required_line, "", 1);
            assert!(
                file::WritingConfigFile::parse(&missing).is_err(),
                "expected rejection when removing {required_line}"
            );
        }

        let cross_stage_draft = tracked.replacen(
            "[draft]\n",
            "[draft]\nrevision_prompts_file = \"prompts/writing/revision-prompts.json\"\n",
            1,
        );
        assert!(file::WritingConfigFile::parse(&cross_stage_draft).is_err());

        let cross_stage_revision = tracked.replacen(
            "[revision]\n",
            "[revision]\ndraft_task_file = \"prompts/writing/draft-task.md\"\n",
            1,
        );
        assert!(file::WritingConfigFile::parse(&cross_stage_revision).is_err());

        let compact = tracked.replace(
            "history = \"full\"",
            "history = { compaction_limit = 60000, retain_turns = 8 }",
        );
        let compact_draft = file::WritingConfigFile::parse(&compact)
            .unwrap()
            .draft(std::path::Path::new("."))
            .unwrap();
        assert_eq!(
            compact_draft.history,
            HistoryPolicy::compact(60000, 8).unwrap()
        );

        for (limit, retain) in [(512, 8), (60000, 0), (60000, 1001)] {
            assert!(
                HistoryPolicy::compact(limit, retain).is_err(),
                "expected rejection for limit={limit}, retain={retain}"
            );
            let bad_toml = tracked.replace(
                "history = \"full\"",
                &format!("history = {{ compaction_limit = {limit}, retain_turns = {retain} }}"),
            );
            assert!(
                file::WritingConfigFile::parse(&bad_toml).is_err(),
                "expected TOML rejection for limit={limit}, retain={retain}"
            );
        }
    }

    #[test]
    fn empty_world_boundary_and_stage_prompts_are_rejected() {
        let parsed =
            file::WritingConfigFile::parse(include_str!("../../../../writing.toml")).unwrap();
        let draft = parsed.draft(std::path::Path::new(".")).unwrap();
        let revision = parsed.revision(std::path::Path::new(".")).unwrap();

        let mut empty_boundary = draft.clone().into_unchecked();
        empty_boundary.world_boundary = " \t\n".into();
        assert!(empty_boundary.check().is_err());

        let mut empty_task = draft.into_unchecked();
        empty_task.stage_prompts = WritingStagePrompts::Draft {
            task: " \t\n".into(),
        };
        assert!(empty_task.check().is_err());

        for bad_prompts in [
            RevisionPrompts {
                section_intro: " \n".into(),
                continuation_intro: "ok".into(),
                rules: "ok".into(),
            },
            RevisionPrompts {
                section_intro: "ok".into(),
                continuation_intro: " \t".into(),
                rules: "ok".into(),
            },
            RevisionPrompts {
                section_intro: "ok".into(),
                continuation_intro: "ok".into(),
                rules: " \r\n".into(),
            },
        ] {
            let mut raw = revision.clone().into_unchecked();
            raw.stage_prompts = WritingStagePrompts::Revision(bad_prompts);
            assert!(raw.check().is_err());
        }
    }

    #[test]
    fn file_loader_trims_markdown_and_rejects_invalid_revision_prompts_json() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("writer.md"), "system prompt\n").unwrap();
        std::fs::write(dir.path().join("world-boundary.md"), "\n  边界规则。  \n\n").unwrap();
        std::fs::write(dir.path().join("draft-task.md"), "生成下一拍。\n").unwrap();
        std::fs::write(
            dir.path().join("revision-prompts.json"),
            r#"{"section_intro":"A","continuation_intro":"B","rules":"C"}"#,
        )
        .unwrap();

        let toml_source = r#"
version = 6

[draft]
history = "full"
turn_reminder_file = "none"
world_boundary_file = "world-boundary.md"
draft_task_file = "draft-task.md"
instructions_files = ["writer.md"]

[revision]
history = "full"
turn_reminder_file = "none"
world_boundary_file = "world-boundary.md"
revision_prompts_file = "revision-prompts.json"
instructions_files = ["writer.md"]
"#;
        let parsed = file::WritingConfigFile::parse(toml_source).unwrap();
        let draft = parsed.draft(dir.path()).unwrap();
        assert_eq!(draft.world_boundary, "边界规则。");
        assert_eq!(draft.draft_task(), Some("生成下一拍。"));
        let revision = parsed.revision(dir.path()).unwrap();
        assert_eq!(revision.world_boundary, "边界规则。");
        assert_eq!(
            revision.revision_prompts(),
            Some(&RevisionPrompts {
                section_intro: "A".into(),
                continuation_intro: "B".into(),
                rules: "C".into(),
            })
        );

        for invalid_json in [
            "{invalid json",
            r#"{"section_intro":"A","continuation_intro":"B"}"#,
            r#"{"section_intro":"A","continuation_intro":"B","rules":"C","extra":"nope"}"#,
        ] {
            std::fs::write(dir.path().join("revision-prompts.json"), invalid_json).unwrap();
            let err = parsed.revision(dir.path()).err().unwrap();
            assert!(
                err.to_string().contains("revision-prompts.json"),
                "expected file attribution in {err}"
            );
        }

        std::fs::write(
            dir.path().join("revision-prompts.json"),
            r#"{"section_intro":"A","continuation_intro":"B","rules":"  \n"}"#,
        )
        .unwrap();
        assert!(parsed.revision(dir.path()).is_err());
    }
}
