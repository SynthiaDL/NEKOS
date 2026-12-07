//! Post-planning world products, review feedback boundary and commit encoding.
use crate::components::planning::output::{ReviewView, WorldInputs, WriterContracts, WritingView};
use crate::components::planning::state::{
    CheckedPlanningState, PlanningState, StoredPlanningState,
};

/// Tentative planning product with a private world representation.
///
/// ```compile_fail
/// use nekos::components::planning::PlannedWorld;
/// fn mutate(plan: &mut PlannedWorld) {
///     plan.snapshot.drama = None;
/// }
/// ```
#[derive(Debug, Clone)]
pub struct PlannedWorld {
    snapshot: CheckedPlanningState,
    inputs: WorldInputs,
    writer_contracts: WriterContracts,
    payoff_backoff_schedule: Vec<usize>,
}

impl PlannedWorld {
    pub(crate) fn state(&self) -> &CheckedPlanningState {
        &self.snapshot
    }

    pub(super) fn new(
        snapshot: CheckedPlanningState,
        inputs: WorldInputs,
        writer_contracts: WriterContracts,
        payoff_backoff_schedule: Vec<usize>,
    ) -> Self {
        Self {
            snapshot,
            inputs,
            writer_contracts,
            payoff_backoff_schedule,
        }
    }

    pub(in crate::components) fn into_commit(self) -> PlanningCommit {
        PlanningCommit {
            snapshot: self.snapshot,
        }
    }
}

/// The tentative plan owned by review. Only Planning can inspect or mutate its world representation.
pub struct PlanReview {
    plan: Option<PlannedWorld>,
    proposals: crate::components::planning::proposals::ProposalCatalog,
    rejections: Vec<crate::components::planning::proposals::RejectionRecord>,
    previous_rejections: usize,
    turn: usize,
}

impl PlanReview {
    pub fn new(plan: Option<PlannedWorld>, turn: usize) -> Self {
        let drama = plan.as_ref().and_then(|p| p.snapshot.drama.as_ref());
        let proposals = crate::components::planning::proposals::ProposalCatalog::new(
            drama
                .map(|s| crate::components::planning::proposals::catalog(s, turn))
                .unwrap_or_default(),
        );
        let rejections = drama
            .map(|s| s.creative.proposal_rejections.clone())
            .unwrap_or_default();
        let previous_rejections = rejections.len();
        Self {
            plan,
            proposals,
            rejections,
            previous_rejections,
            turn,
        }
    }

    pub fn into_parts(
        mut self,
    ) -> (
        Option<PlannedWorld>,
        Vec<crate::components::planning::proposals::RejectionRecord>,
    ) {
        self.refresh();
        self.rejections.drain(..self.previous_rejections);
        (self.plan, self.rejections)
    }

    pub fn proposals(&self) -> &crate::components::planning::proposals::ProposalCatalog {
        &self.proposals
    }

    pub fn rejections(&self) -> &[crate::components::planning::proposals::RejectionRecord] {
        &self.rejections
    }

    pub fn new_rejections(&self) -> &[crate::components::planning::proposals::RejectionRecord] {
        &self.rejections[self.previous_rejections..]
    }

    pub fn merge_feedback(
        &mut self,
        source: &str,
        rejections: &crate::components::planning::proposals::Rejections<
            crate::components::planning::proposals::RejectionsChecked,
        >,
    ) -> crate::components::error::Result<()> {
        if !rejections.belongs_to(&self.proposals) {
            return Err(crate::components::error::Error::InvalidModelOutput(
                "feedback belongs to a different proposal catalog".into(),
            ));
        }
        rejections.merge_into(&mut self.rejections, source, self.turn);
        Ok(())
    }

    pub fn refresh(&mut self) {
        if let Some(plan) = self.plan.as_mut()
            && plan.snapshot.drama.is_some()
        {
            let mut state =
                std::mem::replace(&mut plan.snapshot, CheckedPlanningState::initial()).into_state();
            if let Some(drama) = state.drama.as_mut() {
                drama.reject_proposals(
                    &self.rejections[self.previous_rejections..],
                    &plan.payoff_backoff_schedule,
                );
            }
            plan.snapshot = StoredPlanningState::new(state)
                .check()
                .expect("rejecting drama proposals preserves checked PlanningState invariants");
        }
    }

    pub fn inputs(&self) -> Option<&WorldInputs> {
        self.plan.as_ref().map(|p| &p.inputs)
    }

    pub fn writing_view(&self) -> crate::Result<Option<WritingView<'_>>> {
        self.plan
            .as_ref()
            .map(|p| {
                p.inputs
                    .writing_view(Some(&p.snapshot), self.turn, &p.writer_contracts)
            })
            .transpose()
    }

    pub fn repetition_view(&self) -> Option<crate::components::planning::RepetitionView<'_>> {
        Self::repetition_view_for(
            self.plan.as_ref().map(|p| p.snapshot.as_state()),
            &self.proposals,
            self.turn,
        )
    }

    pub fn repetition_view_for<'a>(
        state: Option<&'a PlanningState>,
        proposals: &'a [crate::components::planning::proposals::Proposal],
        turn: usize,
    ) -> Option<crate::components::planning::RepetitionView<'a>> {
        let active_running_gag = state
            .and_then(|s| s.drama.as_ref())
            .and_then(|d| d.creative.running_gag.as_ref())
            .filter(|g| g.pending_beat_review)
            .map(
                |g| crate::components::planning::output::RunningGagRepetitionView {
                    id: &g.id,
                    premise: &g.premise,
                    actors: &g.actors,
                    next_beat: g.current_beat + 1,
                    closing_beat: g.pending_resolution,
                    prior_beats: &g.prior_beats,
                },
            );
        let view = crate::components::planning::RepetitionView {
            writing: state.and_then(|s| s.repetition_writing_view(turn)),
            proposals: proposals
                .iter()
                .map(crate::components::planning::proposals::Proposal::reference_view)
                .collect(),
            active_running_gag,
        };
        (!view.is_empty()).then_some(view)
    }

    pub fn proposal_feedback_view(
        &self,
    ) -> crate::components::planning::proposals::ProposalFeedbackView<'_> {
        crate::components::planning::proposals::review_feedback_view(
            &self.proposals,
            &self.rejections,
            self.plan.as_ref().map(|p| p.snapshot.as_state()),
            self.turn,
        )
    }

    pub fn review_view(&self) -> Option<ReviewView<'_>> {
        self.plan.as_ref().map(|p| {
            p.snapshot
                .review_view(self.turn, &p.inputs.background().visible)
        })
    }
}

/// Planning's prepared persistence payload; consumers use its timeline contract and codec.
#[derive(Debug, Clone)]
pub struct PlanningCommit {
    snapshot: CheckedPlanningState,
}

impl PlanningCommit {
    pub fn settled_time(&self) -> Option<&str> {
        self.snapshot.through_time.as_deref()
    }

    pub(crate) fn into_document(
        self,
    ) -> crate::components::persistence::Result<nekos_contracts::persistence::Document> {
        crate::components::planning::persistence::planning_document(&self.snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::context::StoryContext;
    use crate::components::planning::proposals::{ProposalRejection, RejectionScope, Rejections};
    use crate::components::planning::{background::BackgroundUpdate, drama::events::*};
    use crate::components::turns::PreparedTurn;
    use crate::components::writing::TurnDraft;
    use nekos_contracts::persistence::Session;

    const NOW: &str = "2026-10-20T12:00:00Z";

    fn drama_writer_contracts() -> crate::components::planning::drama::brief::DramaWriterContracts {
        static CONTRACTS: std::sync::OnceLock<
            crate::components::planning::drama::brief::DramaWriterContracts,
        > = std::sync::OnceLock::new();
        CONTRACTS
            .get_or_init(|| {
                crate::components::planning::config::file::PlanningConfigFile::parse(include_str!(
                    concat!(env!("CARGO_MANIFEST_DIR"), "/planning.toml")
                ))
                .unwrap()
                .resolve(std::path::Path::new(env!("CARGO_MANIFEST_DIR")))
                .unwrap()
                .unwrap()
                .writer_contracts()
                .drama
                .expect("tracked planning.toml declares drama writer contracts")
            })
            .clone()
    }

    fn plan_with_state(at: &str, state: PlanningState) -> PlannedWorld {
        PlannedWorld::new(
            StoredPlanningState::new(state).check().unwrap(),
            WorldInputs::from_background(BackgroundUpdate {
                target_time: at.into(),
                foreground: vec!["a".into()],
                updates: vec![],
                visible: vec![],
                offscreen_exits: vec![],
            })
            .with_timing(NOW, at),
            WriterContracts {
                drama: Some(drama_writer_contracts()),
                environment: None,
                wish: None,
                relationship: None,
            },
            vec![3, 6, 12],
        )
    }

    fn plan(at: &str) -> PlannedWorld {
        plan_with_state(
            at,
            PlanningState {
                through_time: Some(at.into()),
                ..PlanningState::default()
            },
        )
    }

    #[test]
    fn feedback_updates_views_and_commit_without_modifying_original_plan_or_facts() {
        let mut state = PlanningState {
            through_time: Some(NOW.into()),
            ..PlanningState::default()
        };
        let drama = state.drama.as_mut().unwrap();
        drama.creative.hooks.push(Hook {
            id: "hook".into(),
            proposal: HookCandidate {
                detail: "established detail".into(),
                existing_evidence: None,
                earliest_time: None,
            },
            status: HookStatus::Ready,
            evidence: vec![Citation { turn: 2 }],
            ready_since: Some(3),
            payoff_backoff_until_turn: None,
            payoff_miss_count: 0,
            created_turn: 2,
            created_at: NOW.into(),
        });
        drama.creative.selected_payoff = Some(SelectedPayoff {
            hook_id: "hook".into(),
            opening: Opening {
                beginning: "rejected opening".into(),
                new_details: vec![],
                actors: vec!["a".into()],
                selection_actors: vec!["a".into()],
                unresolved: "next".into(),
            },
        });
        let plan = plan_with_state(NOW, state);
        let original = plan.snapshot.clone();
        let mut review = PlanReview::new(Some(plan.clone()), 3);
        let mut another_review = PlanReview::new(Some(plan.clone()), 3);
        let checked = Rejections::new(vec![ProposalRejection {
            proposal_ref: "payoff:hook:turn-3".into(),
            scope: RejectionScope::CurrentProposal,
            faulty_premise: "incorrect premise".into(),
            basis: "established evidence".into(),
        }])
        .check(review.proposals(), true)
        .unwrap();
        assert!(another_review.merge_feedback("audit", &checked).is_err());
        assert!(another_review.rejections().is_empty());
        review.merge_feedback("audit", &checked).unwrap();
        review.refresh();
        review.refresh();
        for view in [
            serde_json::to_string(&review.writing_view().unwrap()).unwrap(),
            serde_json::to_string(&review.review_view()).unwrap(),
        ] {
            assert!(!view.contains("rejected opening"));
        }
        assert_eq!(plan.snapshot, original);
        let (reviewed, records) = review.into_parts();
        assert_eq!(records.len(), 1);
        let document = reviewed.unwrap().into_commit().into_document().unwrap();
        let committed: PlanningState = document.decode(PlanningState::VERSION).unwrap();
        let creative = &committed.drama.unwrap().creative;
        let before = &original.as_state().drama.as_ref().unwrap().creative;
        assert_eq!(creative.hooks.len(), before.hooks.len());
        assert_eq!(creative.hooks[0].proposal, before.hooks[0].proposal);
        assert_eq!(creative.hooks[0].evidence, before.hooks[0].evidence);
        assert_eq!(creative.hooks[0].status, before.hooks[0].status);
        // Repeated refresh() must apply CurrentProposal payoff backoff idempotently once.
        assert_eq!(creative.hooks[0].payoff_miss_count, 1);
        assert_eq!(creative.hooks[0].payoff_backoff_until_turn, Some(6));
        assert!(creative.selected_payoff.is_none());
        assert_eq!(creative.proposal_rejections.len(), 1);
    }

    #[test]
    fn plan_review_repetition_view_projects_pending_running_gag_and_excludes_ended_and_metadata() {
        let mut state = PlanningState {
            through_time: Some(NOW.into()),
            ..PlanningState::default()
        };
        let drama = state.drama.as_mut().unwrap();
        drama.creative.running_gag = Some(RunningGag {
            id: "gag-live".into(),
            origin: RunningGagOrigin::ReactiveComedy,
            premise: "LIVE_GAG_PREMISE".into(),
            actors: vec!["a".into()],
            current_beat: 2,
            prior_beats: vec!["beat-1".into(), "beat-2".into()],
            pending_beat_review: true,
            pending_resolution: true,
            status: RunningGagStatus::Active,
            end_reason: None,
            source_turn: 1,
        });
        drama.creative.ended_running_gags.push(RunningGag {
            id: "gag-ended".into(),
            origin: RunningGagOrigin::FacetComedy,
            premise: "ENDED_GAG_PREMISE".into(),
            actors: vec!["a".into()],
            current_beat: 1,
            prior_beats: vec!["ended-beat".into()],
            pending_beat_review: false,
            pending_resolution: false,
            status: RunningGagStatus::Resolved,
            end_reason: Some("ENDED_GAG_REASON".into()),
            source_turn: 1,
        });
        let plan = plan_with_state(NOW, state.clone());

        let review = PlanReview::new(Some(plan), 3);
        let view = review.repetition_view().expect("active running gag view");
        let json = serde_json::to_value(&view).unwrap();
        let serialized = json.to_string();
        assert_eq!(json["active_running_gag"]["id"], "gag-live");
        assert_eq!(json["active_running_gag"]["premise"], "LIVE_GAG_PREMISE");
        assert_eq!(json["active_running_gag"]["actors"], serde_json::json!(["a"]));
        assert_eq!(json["active_running_gag"]["next_beat"], 3);
        assert_eq!(json["active_running_gag"]["closing_beat"], true);
        assert_eq!(
            json["active_running_gag"]["prior_beats"],
            serde_json::json!(["beat-1", "beat-2"])
        );
        for forbidden in [
            "origin",
            "source_turn",
            "ended_running_gags",
            "gag-ended",
            "ENDED_GAG_PREMISE",
            "ENDED_GAG_REASON",
        ] {
            assert!(
                !serialized.contains(forbidden),
                "repetition_view must exclude `{forbidden}`: {serialized}"
            );
        }

        state
            .drama
            .as_mut()
            .unwrap()
            .creative
            .running_gag
            .as_mut()
            .unwrap()
            .pending_beat_review = false;
        let inactive = PlanReview::new(Some(plan_with_state(NOW, state)), 3);
        assert!(inactive.repetition_view().is_none());
    }

    #[test]
    fn turn_completion_checks_timeline_and_preserves_planning_document() {
        let context = StoryContext {
            session: Session {
                id: "session".into(),
                player_character: "player".into(),
                scene_id: None,
                fork_origin: None,
                last_turn_id: None,
                context_revision: 0,
            },
            current_time: NOW.into(),
            scene_context: String::new(),
            transcript: vec![],
        };
        let draft = TurnDraft::new(2, "a: hello".into())
            .check("player")
            .unwrap();
        assert!(
            StoredPlanningState::new(PlanningState {
                through_time: Some("invalid".into()),
                ..PlanningState::default()
            })
            .check()
            .is_err()
        );
        assert!(
            PreparedTurn::new(&context, draft.clone(), Some(plan("2026-10-20T11:59:00Z"))).is_err()
        );
        for (planned, expected_end) in [
            (None, "2026-10-20T12:02:00Z"),
            (Some(plan(NOW)), "2026-10-20T12:02:00Z"),
            (Some(plan("2026-10-20T12:10:00Z")), "2026-10-20T12:12:00Z"),
        ] {
            let original = planned.as_ref().map(|p| p.snapshot.as_state().clone());
            let prepared = PreparedTurn::new(&context, draft.clone(), planned).unwrap();
            assert_eq!(prepared.end_time(), expected_end);
            assert_eq!(prepared.draft(), &draft);
            let decoded = prepared.world_snapshot().map(|p| {
                p.clone()
                    .into_document()
                    .unwrap()
                    .decode::<PlanningState>(PlanningState::VERSION)
                    .unwrap()
            });
            assert_eq!(decoded, original);
        }
    }
}
