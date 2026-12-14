use super::*;

use crate::components::test_config::{base, load_review, review as config, source};

#[test]
fn continuity_binding_follows_task_when_audits_are_reordered() {
    let mut raw = config();
    let original_id = raw
        .audits
        .iter()
        .find(|audit| audit.task == AuditTask::Continuity)
        .unwrap()
        .id
        .clone();
    raw.audits.reverse();
    let checked = raw.check().unwrap();
    assert_eq!(checked.continuity().id, original_id);
    assert_eq!(checked.audits[checked.continuity_index()].id, original_id);
}

#[test]
fn invalid_continuity_cardinality_is_rejected_before_execution() {
    let mut missing = config();
    missing
        .audits
        .retain(|audit| audit.task != AuditTask::Continuity);
    assert!(
        missing
            .check()
            .unwrap_err()
            .to_string()
            .contains("missing continuity")
    );
    let mut duplicate = config();
    let other = duplicate
        .audits
        .iter_mut()
        .find(|audit| audit.task != AuditTask::Continuity)
        .unwrap();
    other.task = AuditTask::Continuity;
    assert!(
        duplicate
            .check()
            .unwrap_err()
            .to_string()
            .contains("duplicate continuity")
    );
}

#[test]
fn audits_cannot_reuse_reserved_post_revision_source_ids() {
    for reserved in ["revision_continuity", "verification"] {
        let mut raw = config();
        raw.audits[0].id = AuditId::new(reserved).unwrap();
        let err = raw.check().unwrap_err();
        assert!(err.to_string().contains("reserved"), "{reserved}: {err}");
    }
}

#[test]
fn file_resolves_shared_and_task_specific_instructions_and_expression_context() {
    let checked = file::load_review_config(&base().join("review.toml")).unwrap();
    let expected = &checked.verification.instructions;
    assert!(expected.contains("fixture shared-review-base"));
    assert_eq!(&checked.revision_continuity.instructions, expected);
    let shared_audits: Vec<_> = checked
        .audits
        .iter()
        .filter(|a| a.prefix_scope == PrefixScope::Shared("review_full".into()))
        .collect();
    assert_eq!(shared_audits.len(), 2);
    let shared_ids: Vec<_> = shared_audits.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(
        shared_ids,
        vec!["continuity_provenance", "interaction_continuity"]
    );
    for audit in shared_audits {
        assert_eq!(
            &audit.instructions, expected,
            "audit {} must share identical instructions for review_full shared prefix reuse",
            audit.id
        );
        assert_eq!(audit.history, checked.verification.history);
        assert_eq!(
            audit.task_instructions.trim(),
            format!("fixture {}", audit.id)
        );
    }
    assert_eq!(
        checked.verification.task_instructions.trim(),
        "fixture verification"
    );
    assert_eq!(
        checked.revision_continuity.task_instructions.trim(),
        "fixture revision-continuity"
    );
    assert!(!expected.contains("FIXTURE_EXPRESSION_STYLE"));
    let self_ref = checked
        .audits
        .iter()
        .find(|a| a.id.as_str() == "self_reference")
        .expect("self_reference audit");
    assert_eq!(
        self_ref.prefix_scope,
        PrefixScope::Shared("review_self_reference".into())
    );
    assert!(!self_ref.instructions.contains("FIXTURE_EXPRESSION_STYLE"));
    assert!(!self_ref.task_instructions.trim().is_empty());
    let stable_character = checked
        .audits
        .iter()
        .find(|a| a.id.as_str() == "stable_character")
        .expect("stable_character audit");
    assert_eq!(
        stable_character.prefix_scope,
        PrefixScope::Shared("review_stable_character".into())
    );
    assert!(
        stable_character
            .instructions
            .contains("FIXTURE_EXPRESSION_STYLE")
    );
    assert!(
        stable_character
            .instructions
            .contains("fixture shared-review-base")
    );
    assert_eq!(
        stable_character.task_instructions.trim(),
        "fixture stable_character"
    );
    let argon = checked
        .expression_tasks
        .iter()
        .find(|t| t.id == "argon_expression")
        .expect("argon_expression task");
    assert!(!argon.context.scene);
    let policies = checked.all_history_policies();
    assert_eq!(
        policies.len(),
        3 + checked.audits.len() + checked.expression_tasks.len()
    );
    assert!(policies.iter().any(|(k, _)| k == "verification"));
    assert!(policies.iter().any(|(k, _)| k == "repetition"));
    assert!(
        policies
            .iter()
            .any(|(k, _)| k == "expression_tasks.argon_expression")
    );
}

#[test]
fn shared_prefix_scope_requires_identical_history_policies() {
    let compact = HistoryPolicy::compact(55_000, 5).unwrap();
    let mut mismatch_audit = config();
    let shared = mismatch_audit
        .audits
        .iter_mut()
        .find(|a| a.prefix_scope == PrefixScope::Shared("review_full".into()))
        .unwrap();
    shared.history = compact;
    let err = mismatch_audit.check().unwrap_err().to_string();
    assert!(err.contains("review_full"), "{err}");
    assert!(err.contains("mismatched history policies"), "{err}");

    let mut mismatch_stage = config();
    mismatch_stage.revision_continuity.history = compact;
    let err = mismatch_stage.check().unwrap_err().to_string();
    assert!(err.contains("review_full"), "{err}");

    // Private scopes may freely use distinct history policies, as may distinct shared scopes.
    let mut allowed = config();
    allowed.verification.prefix_scope = PrefixScope::Private;
    allowed.verification.history = compact;
    allowed.audits[0].prefix_scope = PrefixScope::Private;
    allowed.audits[0].history = HistoryPolicy::full();
    allowed.check().unwrap();
}

#[test]
fn repetition_history_retain_turns_cannot_be_smaller_than_replay_window() {
    let mut bad = config();
    bad.repetition.replay_window = 16;
    bad.repetition.history = HistoryPolicy::compact(55_000, 15).unwrap();
    let err = bad.check().unwrap_err().to_string();
    assert!(err.contains("repetition.replay_window"), "{err}");

    let mut ok_exact = config();
    ok_exact.repetition.replay_window = 16;
    ok_exact.repetition.history = HistoryPolicy::compact(55_000, 16).unwrap();
    ok_exact.check().unwrap();

    let mut ok_full = config();
    ok_full.repetition.history = HistoryPolicy::full();
    ok_full.check().unwrap();
}

#[test]
fn review_config_rejects_obsolete_version() {
    let mut value = source("review.toml");
    value["version"] = (REVIEW_CONFIG_VERSION - 1).into();
    let err = file::ReviewConfigFile::parse(&toml::to_string(&value).unwrap())
        .err()
        .unwrap()
        .to_string();
    assert!(err.contains("unsupported review config version"), "{err}");
}

#[test]
fn review_prompts_reject_empty_or_untrimmed_fields() {
    let mut blank = config();
    blank.prompts.world_header_note = "   ".into();
    let err = blank.check().unwrap_err().to_string();
    assert!(err.contains("prompts.world_header_note"), "{err}");

    let mut untrimmed = config();
    untrimmed.prompts.findings_intro = " 请落实 ".into();
    let err = untrimmed.check().unwrap_err().to_string();
    assert!(err.contains("prompts.findings_intro"), "{err}");

    let mut blank_writer_intro = config();
    blank_writer_intro
        .prompts
        .writer_rejection_requirements_intro = "  ".into();
    let err = blank_writer_intro.check().unwrap_err().to_string();
    assert!(
        err.contains("prompts.writer_rejection_requirements_intro"),
        "{err}"
    );
}

#[test]
fn disabled_repetition_and_expression_tasks_skip_prompt_file_reads() {
    let mut value = source("review.toml");
    value["repetition"]["enabled"] = false.into();
    value["expression_tasks"][0]["enabled"] = false.into();
    value["repetition"]["finding_intro_file"] = "missing-finding-intro.md".into();
    value["expression_tasks"][0]["preservation_note_file"] = "missing-preservation.md".into();
    let checked = load_review(&value).unwrap();
    assert!(!checked.repetition.enabled);
    assert!(checked.repetition.finding_intro.is_empty());
    assert!(!checked.expression_tasks[0].enabled);
    assert!(checked.expression_tasks[0].preservation_note.is_empty());

    value["repetition"]["enabled"] = true.into();
    let err = load_review(&value).unwrap_err();
    assert!(
        err.to_string().contains("missing-finding-intro.md"),
        "{err}"
    );

    value["repetition"]["enabled"] = false.into();
    value["expression_tasks"][0]["enabled"] = true.into();
    let err = load_review(&value).unwrap_err();
    assert!(err.to_string().contains("missing-preservation.md"), "{err}");
}
