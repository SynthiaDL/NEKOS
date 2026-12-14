//! Explicit model and sampling projections; archival and diagnostic data stay out.
use super::{ActivityCoupling, DramaState, Replacement, Status, brief::FacetBrief};
use serde::Serialize;

fn is_empty_slice<T>(slice: &[T]) -> bool {
    slice.is_empty()
}

/// Minimal premise & evidence for the single payoff hook selected this turn.
#[derive(Serialize)]
pub struct ReviewSelectedPayoffView<'a> {
    pub hook_id: &'a str,
    pub detail: &'a str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<usize>,
}

/// Slim direction selection for Review (strips facet.id/characters/impact and characterization.id).
#[derive(Serialize)]
pub struct ReviewSelectionView<'a> {
    pub actor: &'a str,
    pub facet: FacetBrief<'a>,
    pub realization: &'a super::realization::Realization,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub characterization: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stays_in: Option<&'a str>,
}

/// Slim direction for Review (omits archival `created_at`/`evidence`/`reason` and opening, which lives in `proposal_catalog`).
#[derive(Serialize)]
pub struct ReviewDirectionView<'a> {
    pub id: &'a str,
    pub selections: Vec<ReviewSelectionView<'a>>,
    pub created_turn: usize,
    pub status: &'a Status,
}

/// Review projection of drama state: excludes open hook pool, activity tables, and proposal duplicates.
#[derive(Serialize)]
pub struct StateView<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    activity_coupling: Option<&'a ActivityCoupling>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selected_payoff: Option<ReviewSelectedPayoffView<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    directions: Vec<ReviewDirectionView<'a>>,
    #[serde(skip_serializing_if = "is_empty_slice")]
    replaced: &'a [Replacement],
}

impl StateView<'_> {
    pub fn is_empty(&self) -> bool {
        self.activity_coupling.is_none()
            && self.selected_payoff.is_none()
            && self.directions.is_empty()
            && self.replaced.is_empty()
    }
}

impl DramaState {
    pub fn review_model_view(&self) -> StateView<'_> {
        let selected_payoff = self.creative.selected_payoff.as_ref().and_then(|sel| {
            self.creative
                .hooks
                .iter()
                .find(|h| h.id == sel.hook_id)
                .map(|h| ReviewSelectedPayoffView {
                    hook_id: &h.id,
                    detail: &h.detail,
                    evidence: h.evidence.iter().map(|c| c.turn).collect(),
                })
        });
        let directions = self
            .directions
            .iter()
            .map(|d| ReviewDirectionView {
                id: &d.core.id,
                selections: d
                    .core
                    .selections
                    .iter()
                    .map(|s| ReviewSelectionView {
                        actor: &s.actor,
                        facet: FacetBrief::from(&s.facet),
                        realization: &s.realization,
                        characterization: s
                            .characterization
                            .as_ref()
                            .map(|c| c.characterization.as_str()),
                        stays_in: s.stays_in.as_deref(),
                    })
                    .collect(),
                created_turn: d.core.created_turn,
                status: &d.core.status,
            })
            .collect();
        StateView {
            activity_coupling: self.activity_coupling.as_ref(),
            selected_payoff,
            directions,
            replaced: &self.replaced,
        }
    }
}

/// A draw is identified by the branch boundary and explicit input, not prompt/trace bytes.
pub fn sampling_seed(root: &str, boundary: Option<&str>, input: &str) -> crate::Result<String> {
    #[derive(Serialize)]
    struct Seed<'a> {
        protocol: &'static str,
        root: &'a str,
        boundary: Option<&'a str>,
        input: &'a str,
    }
    Ok(serde_json::to_string(&Seed {
        protocol: "drama-draw-v2",
        root,
        boundary,
        input,
    })?)
}

#[cfg(test)]
#[path = "projection_tests.rs"]
mod tests;
