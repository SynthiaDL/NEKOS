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

    use crate::components::test_config::{base, draft, revision, source};
    use file::WritingConfigFile;

    fn parse(value: &toml::Value) -> Result<WritingConfigFile> {
        WritingConfigFile::parse(&toml::to_string(value).unwrap())
    }

    #[test]
    fn removed_expression_draw_configuration_is_rejected() {
        let mut value = source("writing.toml");
        let styles = toml::Value::Table(toml::toml! {
            enabled = false
            shared_catalog_file = "missing.json"
            character_catalog_files = []
        });
        assert!(
            value["draft"]
                .as_table_mut()
                .unwrap()
                .insert("expression_styles".into(), styles)
                .is_none()
        );
        let err = parse(&value).err().unwrap();
        assert!(err.to_string().contains("expression_styles"), "{err}");
    }

    #[test]
    fn changing_checked_instructions_requires_validation_again() {
        let mut raw = draft().into_unchecked();
        raw.instructions = " \t\n".into();
        assert!(raw.check().is_err());
    }

    #[test]
    fn writer_file_maps_resources_to_the_declared_stage() {
        let parsed = WritingConfigFile::load(&base().join("writing.toml")).unwrap();
        let draft = parsed.draft(base()).unwrap();
        let revision = parsed.revision(base()).unwrap();
        assert_eq!(draft.history, HistoryPolicy::full());
        assert_eq!(revision.history, HistoryPolicy::full());
        assert_eq!(draft.world_boundary, "fixture writer boundary");
        assert_eq!(revision.world_boundary, draft.world_boundary);
        assert_eq!(
            draft.draft_task(),
            Some("测试初稿：依系统指令生成下一互动拍。")
        );
        assert!(draft.revision_prompts().is_none());
        assert!(revision.draft_task().is_none());
        let prompts = revision.revision_prompts().unwrap();
        assert_eq!(prompts.section_intro, "测试返修开头");
        assert_eq!(
            prompts.continuation_intro,
            "测试继续：针对你上一轮刚输出的待修订稿"
        );
        assert_eq!(prompts.rules, "测试返修规则");
    }

    #[test]
    fn writer_file_rejects_old_versions_removed_fields_and_cross_stage_keys() {
        let sample = source("writing.toml");
        for stale in [4, 5] {
            let mut value = sample.clone();
            value["version"] = stale.into();
            let err = parse(&value).err().unwrap();
            assert!(
                err.to_string()
                    .contains("unsupported writing config version")
            );
        }

        for (stage, required, forbidden) in [
            ("draft", "draft_task_file", "revision_prompts_file"),
            ("revision", "revision_prompts_file", "draft_task_file"),
        ] {
            for key in ["history", "world_boundary_file", required] {
                let mut value = sample.clone();
                value[stage].as_table_mut().unwrap().remove(key).unwrap();
                let err = parse(&value).err().unwrap();
                assert!(err.to_string().contains(key), "{err}");
            }
            for (key, field) in [
                ("thinking_enabled", true.into()),
                ("retain_attempt_thought_signatures", true.into()),
                (forbidden, "cross-stage.md".into()),
            ] {
                let mut value = sample.clone();
                assert!(
                    value[stage]
                        .as_table_mut()
                        .unwrap()
                        .insert(key.into(), field)
                        .is_none()
                );
                let err = parse(&value).err().unwrap();
                assert!(err.to_string().contains(key), "{err}");
            }
        }
    }

    #[test]
    fn writer_file_validates_history_policy_for_each_stage() {
        for stage in ["draft", "revision"] {
            let mut value = source("writing.toml");
            value[stage]["history"] = toml::Value::Table(toml::toml! {
                compaction_limit = 60000
                retain_turns = 8
            });
            let parsed = parse(&value).unwrap();
            let settings = if stage == "draft" {
                parsed.draft(base()).unwrap()
            } else {
                parsed.revision(base()).unwrap()
            };
            assert_eq!(settings.history, HistoryPolicy::compact(60000, 8).unwrap());
            for (limit, retain) in [(512, 8), (60000, 0), (60000, 1001)] {
                value[stage]["history"]["compaction_limit"] = limit.into();
                value[stage]["history"]["retain_turns"] = retain.into();
                assert!(
                    parse(&value).is_err(),
                    "{stage} limit={limit}, retain={retain}"
                );
            }
        }
    }

    #[test]
    fn empty_world_boundary_and_stage_prompts_are_rejected() {
        let draft = draft();
        let revision = revision();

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
