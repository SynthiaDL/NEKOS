//! Post-planning world products, review feedback boundary and commit encoding.
use crate::components::planning::output::{ReviewView, WorldInputs, WriterContracts, WritingView};
use crate::components::planning::state::PlanningState;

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
    snapshot: PlanningState,
    inputs: WorldInputs,
    writer_contracts: WriterContracts,
    payoff_backoff_schedule: Vec<usize>,
}

impl PlannedWorld {
    pub(crate) fn state(&self) -> &PlanningState {
        &self.snapshot
    }

    pub(super) fn new(
        snapshot: PlanningState,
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
            && let Some(state) = plan.snapshot.drama.as_mut()
        {
            crate::components::planning::proposals::apply(
                state,
                &self.rejections[self.previous_rejections..],
                &plan.payoff_backoff_schedule,
            );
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
        let active_running_gag = self
            .plan
            .as_ref()
            .and_then(|p| p.snapshot.drama.as_ref())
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
            writing: self
                .plan
                .as_ref()
                .and_then(|p| p.snapshot.repetition_writing_view(self.turn)),
            proposals: self
                .proposals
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
            self.plan.as_ref().map(|p| &p.snapshot),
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
    snapshot: PlanningState,
}

impl PlanningCommit {
    pub fn settled_time(&self) -> Option<&str> {
        self.snapshot.through_time.as_deref()
    }

    pub(crate) fn into_document(
        self,
    ) -> Result<nekos_contracts::persistence::Document, nekos_contracts::persistence::DocumentError>
    {
        nekos_contracts::persistence::Document::encode(
            crate::components::planning::persistence::PLANNING,
            self.snapshot.version,
            &self.snapshot,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::context::StoryContext;
    use crate::components::planning::proposals::{ProposalRejection, RejectionScope, Rejections};
    use crate::components::planning::{background::BackgroundUpdate, drama::events::*};
    use crate::components::turns::{PreparedTurn, PreparedTurnParts};
    use crate::components::writing::TurnDraft;
    use nekos_contracts::persistence::Session;

    const NOW: &str = "2026-10-20T12:00:00Z";

    fn plan(at: &str) -> PlannedWorld {
        PlannedWorld::new(
            PlanningState {
                through_time: Some(at.into()),
                ..PlanningState::default()
            },
            WorldInputs::from_background(BackgroundUpdate {
                target_time: at.into(),
                foreground: vec!["a".into()],
                updates: vec![],
                visible: vec![],
                offscreen_exits: vec![],
            })
            .with_timing(NOW, at),
            WriterContracts {
                drama: Some(
                    crate::components::planning::drama::brief::test_drama_writer_contracts(),
                ),
                environment: None,
                wish: None,
                relationship: None,
            },
            vec![3, 6, 12],
        )
    }

    #[test]
    fn feedback_updates_views_and_commit_without_modifying_original_plan_or_facts() {
        let mut plan = plan(NOW);
        let drama = plan.snapshot.drama.as_mut().unwrap();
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
        let before = &original.drama.unwrap().creative;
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
        for at in ["2026-10-20T11:59:00Z", "invalid"] {
            assert!(PreparedTurn::new(&context, draft.clone(), Some(plan(at))).is_err());
        }
        for (planned, expected_end) in [
            (None, "2026-10-20T12:02:00Z"),
            (Some(plan(NOW)), "2026-10-20T12:02:00Z"),
            (Some(plan("2026-10-20T12:10:00Z")), "2026-10-20T12:12:00Z"),
        ] {
            let original = planned.as_ref().map(|p| p.snapshot.clone());
            let PreparedTurnParts {
                world_snapshot: world,
                end_time: end,
                result,
            } = PreparedTurn::new(&context, draft.clone(), planned)
                .unwrap()
                .into_parts();
            assert_eq!(end, expected_end);
            assert_eq!(result, draft);
            let decoded = world.map(|p| {
                p.into_document()
                    .unwrap()
                    .decode::<PlanningState>(PlanningState::VERSION)
                    .unwrap()
            });
            assert_eq!(decoded, original);
        }
    }
}
