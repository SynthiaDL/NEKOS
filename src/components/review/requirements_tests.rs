use super::*;
use crate::components::review::auditing::{Assessment, Evidence};
use crate::components::test_config::review_prompts;
fn finding(source: &str, scope: RequirementScope, review: &str) -> Finding {
    Finding {
        source: source.into(),
        scope,
        requires_revision: true,
        review: review.into(),
        repair_guidance: None,
        rejections: None,
    }
}
#[test]
fn scope_survives_renaming_and_names_cannot_grant_soft_exemption() {
    let prompts = review_prompts();
    let requirements = RepairRequirements::new(
        vec![
            finding(
                "expression_style_frequency",
                RequirementScope::Required,
                "repair the fact",
            ),
            finding(
                "renamed_arbitrary_label",
                RequirementScope::AuthorizedAdjustment,
                "adjust expression",
            ),
        ],
        vec![],
        &[],
    )
    .unwrap();
    let rendered = requirements.verification(&prompts);
    let (required, authorized) = rendered.split_once("## 已授权的软调整").unwrap();
    assert!(required.contains("repair the fact"));
    assert!(!required.contains("adjust expression"));
    assert!(authorized.contains("adjust expression"));
    assert!(requirements.repair(&prompts).contains("repair the fact"));
    assert!(requirements.repair(&prompts).contains("adjust expression"));
}
#[test]
fn retry_preserves_original_targets_and_separate_verification_scope() {
    let prompts = review_prompts();
    let requirements = RepairRequirements::new(
        vec![
            finding("hard", RequirementScope::Required, "original fact"),
            finding(
                "soft",
                RequirementScope::AuthorizedAdjustment,
                "authorized expression",
            ),
        ],
        vec!["do not redraw".into()],
        &[],
    )
    .unwrap();
    let candidate = crate::components::writing::TurnDraft::new(99, "candidate".into())
        .check("player")
        .unwrap();
    let mut state = RevisionState::new(requirements);
    state.retry(candidate, "first failure".into());
    assert!(state.repair(&prompts).contains("original fact"));
    assert!(state.repair(&prompts).contains("do not redraw"));
    assert!(state.repair(&prompts).contains("first failure"));
    assert!(state.verification(&prompts).contains("已授权的软调整"));
    let next = crate::components::writing::TurnDraft::new(100, "next".into())
        .check("player")
        .unwrap();
    state.retry(next, "latest failure".into());
    assert!(state.repair(&prompts).contains("original fact"));
    assert!(state.repair(&prompts).contains("latest failure"));
    assert!(!state.repair(&prompts).contains("first failure"));
}
#[test]
fn domain_acceptance_requires_both_checks_and_uses_continuity_time() {
    let prompts = review_prompts();
    for (verified, continuous) in [(true, true), (false, true), (true, false), (false, false)] {
        let candidate = crate::components::writing::TurnDraft::new(99, "candidate".into())
            .check("player")
            .unwrap();
        let requirements = RepairRequirements::new(
            vec![finding("audit", RequirementScope::Required, "repair")],
            vec![],
            &[],
        )
        .unwrap();
        let mut state = RevisionState::new(requirements);
        let mut continuity_finding = finding(
            "renamed continuity",
            RequirementScope::Required,
            "continuity defect",
        );
        continuity_finding.requires_revision = !continuous;
        let continuity = Assessment {
            finding: continuity_finding,
            evidence: Evidence::Continuity { elapsed_minutes: 7 },
        };
        let mut world_context = ReviewWorldContext::new(
            None,
            1,
            "draft-boundary".into(),
            "revision-boundary".into(),
            prompts.clone(),
        )
        .unwrap();
        let decision = state
            .assess(
                candidate,
                ReviewResult::<CheckedVerificationResult>::new(
                    crate::components::review::types::VerificationResult::new(
                        crate::components::review::types::VerificationResultData {
                            proposal_rejections: vec![],
                            passed: verified,
                            review: "verification defect".into(),
                        },
                    )
                    .check(),
                )
                .check(world_context.proposals())
                .unwrap(),
                continuity,
                &mut world_context,
            )
            .unwrap();
        match decision {
            RevisionDecision::Accepted(draft) => {
                assert!(verified && continuous);
                assert_eq!(draft.elapsed_minutes, 7);
            }
            RevisionDecision::Rejected {
                source,
                review,
                candidate,
            } => {
                assert!(!verified || !continuous);
                if !verified && !continuous {
                    assert_eq!(source, "review verification and revised continuity audit");
                    assert!(review.contains("verification defect"));
                    assert!(review.contains("continuity defect"));
                    state.retry(candidate, review);
                    assert!(state.repair(&prompts).contains("verification defect"));
                    assert!(state.repair(&prompts).contains("continuity defect"));
                }
            }
        }
    }
}
#[test]
fn repair_isolates_proposal_ref_sources_and_verification_phrasing_while_verification_keeps_them() {
    use crate::components::planning::proposals::{
        Proposal, ProposalContent, ProposalRejection, RejectionScope,
    };
    let prompts = review_prompts();
    let rejections = vec![
        RejectionRecord {
            turn: 3,
            sources: vec!["SECRET_AUDIT_SOURCE_A".into()],
            rejection: ProposalRejection {
                proposal_ref: "payoff:hk-secret:turn-3".into(),
                scope: RejectionScope::CurrentProposal,
                faulty_premise: "FAULTY_PREMISE_CURRENT".into(),
                basis: "BASIS_CURRENT".into(),
            },
            original: Proposal {
                reference: "payoff:hk-secret:turn-3".into(),
                content: ProposalContent::Payoff {
                    hook_id: "hk-secret".into(),
                    source: crate::components::planning::proposals::PayoffSource::Archived {
                        cue: "SECRET_ORIGINAL_OPENING".into(),
                        actors: vec!["红豆".into()],
                        selection_actors: vec!["红豆".into()],
                    },
                },
            },
        },
        RejectionRecord {
            turn: 3,
            sources: vec!["SECRET_AUDIT_SOURCE_B".into()],
            rejection: ProposalRejection {
                proposal_ref: "opening:dir-secret:turn-3".into(),
                scope: RejectionScope::FuturePlan {
                    impact: "FUTURE_IMPACT_BOUNDARY".into(),
                },
                faulty_premise: "FAULTY_PREMISE_FUTURE".into(),
                basis: "BASIS_FUTURE".into(),
            },
            original: Proposal {
                reference: "opening:dir-secret:turn-3".into(),
                content: ProposalContent::Payoff {
                    hook_id: "dir-secret".into(),
                    source: crate::components::planning::proposals::PayoffSource::Archived {
                        cue: "SECRET_FUTURE_ORIGINAL".into(),
                        actors: vec!["红豆".into()],
                        selection_actors: vec!["红豆".into()],
                    },
                },
            },
        },
    ];
    let requirements = RepairRequirements::new(
        vec![finding(
            "continuity_provenance",
            RequirementScope::Required,
            "修复时间线。",
        )],
        vec![],
        &rejections,
    )
    .unwrap();

    let repair = requirements.repair(&prompts);
    assert!(repair.contains(&prompts.writer_rejection_requirements_intro));
    assert!(repair.contains("FAULTY_PREMISE_CURRENT"));
    assert!(repair.contains("BASIS_CURRENT"));
    assert!(repair.contains("FAULTY_PREMISE_FUTURE"));
    assert!(repair.contains("BASIS_FUTURE"));
    assert!(repair.contains("FUTURE_IMPACT_BOUNDARY"));
    for forbidden in [
        "proposal_ref",
        "payoff:hk-secret:turn-3",
        "opening:dir-secret:turn-3",
        "SECRET_AUDIT_SOURCE_A",
        "SECRET_AUDIT_SOURCE_B",
        "\"sources\"",
        "SECRET_ORIGINAL_OPENING",
        "SECRET_FUTURE_ORIGINAL",
        prompts.rejection_requirements_intro.as_str(),
    ] {
        assert!(
            !repair.contains(forbidden),
            "repair() must not leak `{forbidden}`: {repair}"
        );
    }

    let revision_cfg = crate::components::test_config::revision();
    let story = crate::components::context::StoryContext {
        session: nekos_contracts::persistence::Session {
            id: "sess-rev".into(),
            player_character: "嘉祥".into(),
            scene_id: None,
            fork_origin: None,
            last_turn_id: None,
            context_revision: 0,
        },
        current_time: "2026-09-03T12:05:00+09:00".into(),
        scene_context: "客厅".into(),
        transcript: vec![],
    };
    let draft = crate::components::writing::TurnDraft::new(2, "红豆：初稿。".into())
        .check("嘉祥")
        .unwrap();
    let rev_turn = crate::components::writing::requests::writer_revision_turn_input(
        &story,
        "嘉祥：继续。",
        &draft,
        &repair,
        "",
        None,
        &revision_cfg,
    )
    .unwrap();
    let rev_cont = crate::components::writing::requests::writer_revision_continuation_input(
        &repair,
        None,
        &revision_cfg,
    )
    .unwrap();
    for (label, rendered) in [
        ("writer_revision_turn_input", rev_turn),
        ("writer_revision_continuation_input", rev_cont),
    ] {
        assert!(rendered.contains("FAULTY_PREMISE_CURRENT"), "{label}");
        assert!(rendered.contains("FUTURE_IMPACT_BOUNDARY"), "{label}");
        for forbidden in [
            "proposal_ref",
            "payoff:hk-secret:turn-3",
            "opening:dir-secret:turn-3",
            "SECRET_AUDIT_SOURCE_A",
            prompts.rejection_requirements_intro.as_str(),
        ] {
            assert!(
                !rendered.contains(forbidden),
                "{label} must not leak `{forbidden}`"
            );
        }
    }

    let verification = requirements.verification(&prompts);
    assert!(verification.contains(&prompts.rejection_requirements_intro));
    assert!(verification.contains("\"proposal_ref\""));
    assert!(verification.contains("payoff:hk-secret:turn-3"));
    assert!(verification.contains("opening:dir-secret:turn-3"));
    assert!(verification.contains("FAULTY_PREMISE_CURRENT"));
    assert!(verification.contains("BASIS_CURRENT"));
    assert!(verification.contains("FUTURE_IMPACT_BOUNDARY"));
    for forbidden in [
        "SECRET_AUDIT_SOURCE_A",
        "SECRET_AUDIT_SOURCE_B",
        "\"sources\"",
        "SECRET_ORIGINAL_OPENING",
        "SECRET_FUTURE_ORIGINAL",
    ] {
        assert!(
            !verification.contains(forbidden),
            "verification() must not leak `{forbidden}`"
        );
    }
}
