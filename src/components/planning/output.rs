use crate::components::planning::drama::AppearanceBatch;
use crate::components::planning::drama::InterventionAssessment;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
// Structured world-planning results and their model-facing projections.
/// Structured planning data, kept separate from prompt formatting throughout review.
#[derive(Debug, Clone)]
pub struct WorldInputs {
    background: crate::components::planning::background::BackgroundUpdate,
    timing: Option<TimingContract>,
}
#[derive(Debug, Clone)]
pub struct TimingContract {
    previous_time: String,
    narrative_start: String,
}
impl WorldInputs {
    pub fn from_background(
        background: crate::components::planning::background::BackgroundUpdate,
    ) -> Self {
        Self {
            background,
            timing: None,
        }
    }
    #[must_use]
    pub fn with_timing(mut self, previous_time: &str, narrative_start: &str) -> Self {
        self.timing = Some(TimingContract {
            previous_time: previous_time.to_owned(),
            narrative_start: narrative_start.to_owned(),
        });
        self
    }
    pub fn background(&self) -> &crate::components::planning::background::BackgroundUpdate {
        &self.background
    }
    pub fn timing(&self) -> Option<&TimingContract> {
        self.timing.as_ref()
    }
}
impl TimingContract {
    pub fn previous_time(&self) -> &str {
        &self.previous_time
    }
    pub fn narrative_start(&self) -> &str {
        &self.narrative_start
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
/// Merge of independent planning results, accepted atomically.
pub struct WorldPlanningUpdate {
    pub background: crate::components::planning::background::BackgroundUpdate,
    pub drama: Option<InterventionAssessment>,
    pub appearances: Vec<AppearanceBatch>,
}

/// Facts and dramatic opportunities intentionally made available to Writing.
#[derive(Serialize)]
pub struct WritingView<'a> {
    pub current_time: &'a str,
    pub foreground: &'a [String],
    pub visible_changes: &'a [super::background::Perceptible],
    pub drama_directions: Option<super::drama::brief::WriterBrief<'a>>,
}

/// Authoritative facts and provisional proposals intentionally made available to Review.
#[derive(Serialize)]
pub struct ReviewView<'a> {
    version: u32,
    through_time: &'a Option<String>,
    observed_through_turn_id: &'a Option<String>,
    background: &'a super::background::BackgroundState,
    drama: Option<super::drama::projection::StateView<'a>>,
}

impl WorldInputs {
    pub fn writing_view<'a>(
        &'a self,
        snapshot: Option<&'a super::state::PlanningState>,
        turn: usize,
    ) -> WritingView<'a> {
        WritingView {
            current_time: &self.background.target_time,
            foreground: &self.background.foreground,
            visible_changes: &self.background.visible,
            drama_directions: snapshot
                .and_then(|s| s.drama.as_ref())
                .map(|s| s.writer_projection(turn)),
        }
    }
}
impl super::state::PlanningState {
    pub fn review_view(&self) -> ReviewView<'_> {
        ReviewView {
            version: self.version,
            through_time: &self.through_time,
            observed_through_turn_id: &self.observed_through_turn_id,
            background: &self.background,
            drama: self.drama.as_ref().map(|s| s.model_view()),
        }
    }
}
