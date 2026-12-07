//! Typed audit evidence and aggregation of independent capability decisions.
use super::{
    client::ReviewOutput,
    config::{
        CheckedAuditConfig, CheckedReviewConfig, ReviewPrompts, SingleReviewConfig,
        VerificationConfig,
    },
    feedback::ReviewWorldContext,
    inputs::{VerificationCallInput, verification_call_input},
    protocol::{
        FeedbackChecked, ReviewResult, checked_audit, checked_continuity_audit,
        checked_verification,
    },
    requests::{AuditInput, audit_request, continuity_request},
    requirements::{Finding, RepairRequirements, RevisionState, merge_findings},
    types::{
        AuditOutcomeKind, CheckedAuditResult, CheckedContinuityAuditResult,
        CheckedVerificationResult,
    },
};
use crate::Result;
use crate::components::context::{SnapshotIsolation, TurnContext};
use crate::components::error::Error as ComponentError;
use crate::components::writing::CheckedTurnDraft;
use nekos_inference::types::StructuredClient;

pub(crate) enum Evidence {
    Continuity { elapsed_minutes: u32 },
    Character,
    General,
}
pub(crate) struct Assessment {
    pub(crate) finding: Finding,
    pub(crate) evidence: Evidence,
}
impl Assessment {
    pub(crate) fn from_output(
        config: CheckedAuditConfig<'_>,
        value: ReviewResult<CheckedAuditResult, FeedbackChecked>,
    ) -> Self {
        debug_assert_eq!(value.value().kind().task(), config.task);
        let evidence = match value.value().kind() {
            AuditOutcomeKind::Continuity { elapsed_minutes } => {
                Evidence::Continuity { elapsed_minutes }
            }
            AuditOutcomeKind::Character => Evidence::Character,
            AuditOutcomeKind::General => Evidence::General,
        };
        Self {
            finding: Finding::from_audit(config.id.as_str(), value),
            evidence,
        }
    }
    pub(crate) fn from_revision_continuity(
        value: ReviewResult<CheckedContinuityAuditResult, FeedbackChecked>,
    ) -> Self {
        let elapsed_minutes = value.value().elapsed_minutes();
        Self {
            finding: Finding::from_continuity_audit("revision_continuity", value),
            evidence: Evidence::Continuity { elapsed_minutes },
        }
    }
    pub(crate) fn elapsed_minutes(&self) -> Result<u32> {
        match self.evidence {
            Evidence::Continuity { elapsed_minutes } => Ok(elapsed_minutes),
            _ => Err(
                ComponentError::InvalidModelOutput("missing continuity assessment".into()).into(),
            ),
        }
    }
}

pub(crate) struct LocalDecisions {
    repetition_present: bool,
    findings: Vec<Finding>,
    notes: Vec<String>,
}
pub(crate) struct ReviewReport {
    pub(crate) elapsed_minutes: u32,
    pub(crate) repair: Option<RepairRequirements>,
}
impl ReviewReport {
    pub(crate) fn accept_unrevised(&self, draft: CheckedTurnDraft) -> CheckedTurnDraft {
        draft.with_elapsed_minutes(self.elapsed_minutes)
    }
}
pub(crate) async fn audit<R: StructuredClient>(
    client: &R,
    config: CheckedAuditConfig<'_>,
    turn: &TurnContext<'_>,
    world_context: &ReviewWorldContext,
    draft: &CheckedTurnDraft,
    previous: &mut Vec<ReviewOutput<serde_json::Value>>,
) -> Result<ReviewOutput<ReviewResult<CheckedAuditResult, FeedbackChecked>>> {
    let request = audit_request(
        config,
        AuditInput::from_turn(
            turn,
            draft,
            &world_context.review_world_input,
            &world_context.continuity_timing_input,
        ),
    );
    checked_audit(client, world_context.proposals(), request, previous).await
}
pub(crate) async fn check_revision_continuity<R: StructuredClient>(
    client: &R,
    config: &SingleReviewConfig,
    turn: &TurnContext<'_>,
    world_context: &ReviewWorldContext,
    draft: &CheckedTurnDraft,
    previous: &mut Vec<ReviewOutput<serde_json::Value>>,
) -> Result<ReviewOutput<ReviewResult<CheckedContinuityAuditResult, FeedbackChecked>>> {
    let request = continuity_request(
        config,
        AuditInput::from_turn(
            turn,
            draft,
            &world_context.review_world_input,
            &world_context.continuity_timing_input,
        ),
    );
    checked_continuity_audit(client, world_context.proposals(), request, previous).await
}
pub(crate) struct RevisionCheckInput<'a> {
    pub(crate) original: &'a CheckedTurnDraft,
    pub(crate) candidate: &'a CheckedTurnDraft,
    pub(crate) state: &'a RevisionState,
}

pub(crate) async fn verify<R: StructuredClient>(
    client: &R,
    config: &VerificationConfig,
    prompts: &ReviewPrompts,
    turn: &TurnContext<'_>,
    world_context: &ReviewWorldContext,
    check: &RevisionCheckInput<'_>,
    previous: &mut Vec<ReviewOutput<serde_json::Value>>,
) -> Result<ReviewOutput<ReviewResult<CheckedVerificationResult, FeedbackChecked>>> {
    let verification_requirements = check.state.verification(prompts);
    let input = verification_call_input(
        config,
        VerificationCallInput {
            context: turn.context,
            user_input: turn.input,
            world_context_text: &world_context.review_world_input,
            repair_instructions: &verification_requirements,
            original: check.original,
            previous: check.state.candidate(check.original),
            revised: check.candidate,
        },
    );
    let context = turn.snapshot_with_prefix_scope(
        "verification",
        config.history,
        config.prefix_scope.clone(),
        SnapshotIsolation::Strict,
        None,
        input,
    );
    checked_verification(
        client,
        world_context.proposals(),
        &crate::components::prompt::render_player_character(
            &config.instructions,
            &turn.context.session.player_character,
        ),
        context,
        previous,
    )
    .await
}
/// Review combines capability decisions without owning their detection or frequency rules.
pub(crate) fn decide_capabilities(
    config: &CheckedReviewConfig,
    player_character: &str,
    expression_tasks: Vec<crate::components::expression_tasks::policy::Decision>,
    repetition: Option<super::repetition::RepetitionAssessment>,
) -> LocalDecisions {
    let mut findings = Vec::new();
    let mut notes = Vec::new();
    for decision in expression_tasks {
        findings.push(Finding::adjustment(
            &format!("expression_task:{}", decision.task_id),
            decision.requires_revision(),
            decision.repair,
        ));
        if !decision.preservation.is_empty() {
            notes.push(decision.preservation);
        }
    }
    let repetition_present = repetition.is_some();
    if let Some(repetition) = repetition {
        let finding_intro = crate::components::prompt::render_player_character(
            &config.repetition.finding_intro,
            player_character,
        );
        let revision_guidance = crate::components::prompt::render_player_character(
            &config.repetition.revision_guidance,
            player_character,
        );
        findings.push(repetition.finding(&finding_intro, &revision_guidance));
    }
    LocalDecisions {
        repetition_present,
        findings,
        notes,
    }
}
impl ReviewReport {
    pub(crate) fn conclude(
        audits: Vec<Assessment>,
        config: &CheckedReviewConfig,
        player_character: &str,
        mut decisions: LocalDecisions,
        world_context: &mut ReviewWorldContext,
    ) -> Result<ReviewReport> {
        if config.repetition.is_active_for(player_character) != decisions.repetition_present {
            return Err(ComponentError::InvalidModelOutput(
                "repetition result must match explicit enabled configuration".into(),
            )
            .into());
        }
        // The workflow returns one assessment per checked task in configuration order.
        let elapsed_minutes = audits[config.continuity_index()].elapsed_minutes()?;
        let mut findings = audits.into_iter().map(|a| a.finding).collect::<Vec<_>>();
        findings.append(&mut decisions.findings);
        merge_findings(&findings, world_context)?;
        Ok(ReviewReport {
            elapsed_minutes,
            repair: RepairRequirements::new(
                findings,
                decisions.notes,
                world_context.new_rejections(),
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{
        context::{StoryContext, TranscriptTurn},
        planning::{
            background::BackgroundUpdate,
            drama::events::{Citation, Hook, HookCandidate, HookStatus, Opening, SelectedPayoff},
            output::WorldInputs,
            proposals::{
                ProposalCatalog, ProposalRejection, RejectionScope, Rejections, catalog,
                review_feedback_view,
            },
            state::PlanningState,
        },
        review::{
            config::file::ReviewConfigFile,
            inputs::{
                proposal_feedback_input, render_continuity_timing_input,
                render_world_input as render_review_world_input,
            },
            repetition::{RepetitionInput, prepare as prepare_repetition},
            requirements::RequirementScope,
        },
        writing::TurnDraft,
    };
    use nekos_contracts::{
        Usage,
        persistence::{ArchivedTurn, Session},
    };
    use nekos_inference::types::{CacheFuture, ModelMetrics, ModelOutput, StructuredRequest};
    use std::sync::{Arc, Mutex};

    fn checked_review() -> CheckedReviewConfig {
        ReviewConfigFile::parse(include_str!("../../../review.toml"))
            .unwrap()
            .resolve(std::path::Path::new("."))
            .unwrap()
    }

    fn story_context() -> StoryContext {
        StoryContext {
            session: Session {
                id: "sess-audit".into(),
                player_character: "嘉祥".into(),
                scene_id: None,
                fork_origin: None,
                last_turn_id: Some("turn-2".into()),
                context_revision: 0,
            },
            current_time: "2026-09-03T12:05:00+09:00".into(),
            scene_context: "La Soleil 客厅".into(),
            transcript: vec![TranscriptTurn {
                turn: ArchivedTurn {
                    id: "turn-2".into(),
                    session_id: "sess-audit".into(),
                    parent_turn_id: None,
                    request_id: "req-2".into(),
                    turn_sequence: 2,
                    user_input: "嘉祥：晚安。".into(),
                    end_time: "2026-09-03T12:00:00+09:00".into(),
                },
                narrative: "红豆：晚安。".into(),
            }],
        }
    }

    struct RecordingReviewClient {
        requests: Arc<Mutex<Vec<StructuredRequest>>>,
    }

    impl StructuredClient for RecordingReviewClient {
        fn model_name(&self) -> &'static str {
            "recording-review"
        }
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn complete(
            &self,
            request: StructuredRequest,
        ) -> CacheFuture<'_, ModelOutput<serde_json::Value>> {
            let value = if request.schema["properties"].get("elapsed_minutes").is_some() {
                serde_json::json!({
                    "proposal_rejections": [],
                    "requires_revision": false,
                    "review": "通过",
                    "elapsed_minutes": 2
                })
            } else {
                serde_json::json!({
                    "proposal_rejections": [],
                    "requires_revision": false,
                    "review": "通过"
                })
            };
            self.requests.lock().unwrap().push(request);
            Box::pin(async move {
                Ok(ModelOutput {
                    value,
                    usage: Usage::ZERO,
                    metrics: ModelMetrics::default(),
                    input: None,
                    context: (),
                })
            })
        }
    }

    #[test]
    fn decide_capabilities_renders_repetition_prompts_inside_review() {
        let mut raw = checked_review().into_unchecked();
        raw.repetition.finding_intro = "主控 {{PLAYER_CHARACTER}} 的重复检查说明".into();
        raw.repetition.revision_guidance = "面向 {{PLAYER_CHARACTER}} 的返修授权".into();
        let config = raw.check().unwrap();
        let story = story_context();
        let draft = TurnDraft::new(2, "红豆：重复台词。".into())
            .check("嘉祥")
            .unwrap();
        let request = prepare_repetition(
            config.repetition(),
            &RepetitionInput {
                context: &story,
                user_input: "嘉祥：继续。",
                draft: &draft,
                planner_context: None,
                attempt_id: "att-1",
                request_id: "req-3",
            },
        )
        .unwrap();
        let assessment = request
            .decode_and_accept(serde_json::json!({
                "feedback": [{
                    "fragment": "重复台词",
                    "instruction": "换一种表达",
                    "actors": ["红豆"],
                    "evidence": [{
                        "dimension": "recent",
                        "turns": [2]
                    }],
                    "planner_refs": [],
                    "preserve": ["保留当前关系态度"],
                    "editable_scope": "rewrite_realization"
                }]
            }))
            .unwrap();

        let decisions = decide_capabilities(&config, "嘉祥", vec![], Some(assessment));
        assert!(decisions.repetition_present);
        assert_eq!(decisions.findings.len(), 1);
        let finding = &decisions.findings[0];
        assert!(finding.review.contains("主控 嘉祥 的重复检查说明"));
        assert!(!finding.review.contains("{{PLAYER_CHARACTER}}"));
        let guidance = finding.repair_guidance.as_deref().unwrap();
        assert!(guidance.contains("面向 嘉祥 的返修授权"));
        assert!(!guidance.contains("{{PLAYER_CHARACTER}}"));
    }

    #[tokio::test]
    async fn verification_and_revision_continuity_enforce_timing_and_rejected_catalog_boundaries() {
        let config = checked_review();
        let story = story_context();
        let mut planning = PlanningState {
            through_time: Some("2026-09-03T12:05:00+09:00".into()),
            ..PlanningState::default()
        };
        let drama = planning.drama.as_mut().unwrap();
        drama.creative.hooks.push(Hook {
            id: "hk-payoff".into(),
            proposal: HookCandidate {
                detail: "PAYOFF_HOOK_DETAIL".into(),
                existing_evidence: None,
                earliest_time: None,
            },
            status: HookStatus::Ready,
            evidence: vec![Citation { turn: 2 }],
            ready_since: Some(3),
            payoff_backoff_until_turn: None,
            payoff_miss_count: 0,
            created_turn: 2,
            created_at: "2026-09-03T12:00:00+09:00".into(),
        });
        drama.creative.selected_payoff = Some(SelectedPayoff {
            hook_id: "hk-payoff".into(),
            opening: Opening {
                beginning: "REJECTED_PAYOFF_OPENING_TEXT".into(),
                new_details: vec![],
                actors: vec!["红豆".into()],
                selection_actors: vec!["红豆".into()],
                unresolved: "REJECTED_PAYOFF_UNRESOLVED".into(),
            },
        });
        let world_inputs = WorldInputs::from_background(BackgroundUpdate {
            target_time: "2026-09-03T12:05:00+09:00".into(),
            foreground: vec!["红豆".into()],
            updates: vec![],
            visible: vec![],
            offscreen_exits: vec![],
        })
        .with_timing("2026-09-03T12:00:00+09:00", "2026-09-03T12:05:00+09:00");
        let proposals = catalog(planning.drama.as_ref().unwrap(), 3);
        let proposal_catalog = ProposalCatalog::new(proposals.clone());
        let checked_rej = Rejections::new(vec![ProposalRejection {
            proposal_ref: "payoff:hk-payoff:turn-3".into(),
            scope: RejectionScope::CurrentProposal,
            faulty_premise: "VERIFY_FAULTY_PREMISE".into(),
            basis: "VERIFY_BASIS".into(),
        }])
        .check(&proposal_catalog, true)
        .unwrap();
        let mut records = Vec::new();
        checked_rej.merge_into(&mut records, "audit_0", 3);
        planning
            .drama
            .as_mut()
            .unwrap()
            .reject_proposals(&records, &[3, 6, 12]);

        let mut world_context = ReviewWorldContext::new(
            None,
            3,
            "draft-boundary".into(),
            "revision-boundary".into(),
            config.prompts.clone(),
        )
        .unwrap();
        let review_view = planning.review_view(3, &world_inputs.background().visible);
        let metadata = proposal_feedback_input(
            &review_feedback_view(&proposals, &records, Some(&planning), 3),
            &config.prompts,
        );
        world_context.review_world_input =
            render_review_world_input(Some(&review_view), &config.prompts).unwrap() + &metadata;
        world_context.continuity_timing_input =
            render_continuity_timing_input(world_inputs.timing(), &config.prompts);

        let requirements = RepairRequirements::new(
            vec![Finding {
                source: "audit_0".into(),
                scope: RequirementScope::Required,
                requires_revision: true,
                review: "消除错误前提。".into(),
                repair_guidance: None,
                rejections: None,
            }],
            vec![],
            &records,
        )
        .unwrap();
        let state = RevisionState::new(requirements);
        let original = TurnDraft::new(2, "红豆：初稿。".into())
            .check("嘉祥")
            .unwrap();
        let revised = TurnDraft::new(2, "红豆：修订稿。".into())
            .check("嘉祥")
            .unwrap();
        let turn = TurnContext::new(&story, "嘉祥：好。", "req-3", "att-1");

        let client = RecordingReviewClient {
            requests: Arc::new(Mutex::new(Vec::new())),
        };
        let mut prev_verify = Vec::new();
        verify(
            &client,
            &config.verification,
            &config.prompts,
            &turn,
            &world_context,
            &RevisionCheckInput {
                original: &original,
                candidate: &revised,
                state: &state,
            },
            &mut prev_verify,
        )
        .await
        .unwrap();
        let mut prev_cont = Vec::new();
        check_revision_continuity(
            &client,
            &config.revision_continuity,
            &turn,
            &world_context,
            &revised,
            &mut prev_cont,
        )
        .await
        .unwrap();

        let recorded = client.requests.lock().unwrap();
        assert_eq!(recorded.len(), 2);
        let verification_text = recorded[0].input.text();
        let continuity_text = recorded[1].input.text();

        assert!(!verification_text.contains("## 本轮计时契约"));
        assert!(verification_text.contains("payoff:hk-payoff:turn-3"));
        assert!(verification_text.contains("终验检查"));
        assert!(verification_text.contains("\"rejected\":true"));
        assert!(!verification_text.contains("REJECTED_PAYOFF_OPENING_TEXT"));
        assert!(!verification_text.contains("REJECTED_PAYOFF_UNRESOLVED"));

        assert!(continuity_text.contains("## 本轮计时契约"));
        assert!(continuity_text.contains("\"rejected\":true"));
        assert!(!continuity_text.contains("REJECTED_PAYOFF_OPENING_TEXT"));
        assert!(!continuity_text.contains("REJECTED_PAYOFF_UNRESOLVED"));
        assert!(!continuity_text.contains("终验检查"));
    }
}
