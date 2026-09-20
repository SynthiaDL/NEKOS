//! First-stage social routing. Selection is provisional until the turn commits.
use crate::{Error, Result};
use rand::Rng;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InteractionMode {
    NoOpportunity,
    Response,
    Initiative,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum InteractionKind {
    Solo,
    Player,
    Npc,
    Group,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InteractionOption {
    pub kind: InteractionKind,
    pub targets: Vec<String>,
    /// Opportunity, not a prewritten activity or invented historical event.
    pub basis: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InteractionPlan {
    pub mode: InteractionMode,
    pub focus_character: String,
    pub reason: String,
    pub response_anchor: String,
    #[schemars(length(max = 16))]
    pub options: Vec<InteractionOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InteractionSelection {
    pub plan: InteractionPlan,
    pub selected: InteractionOption,
    pub available_kinds: Vec<InteractionKind>,
    pub kind_roll: Option<usize>,
    pub available_option_indices: Vec<usize>,
    pub target_roll: Option<usize>,
    pub selected_index: usize,
}

fn canonical(name: &mut String) {
    if name == "水无月时雨" {
        *name = "时雨".into();
    }
}

impl InteractionPlan {
    pub fn none(reason: &str) -> Self {
        Self {
            mode: InteractionMode::NoOpportunity,
            focus_character: String::new(),
            reason: reason.into(),
            response_anchor: String::new(),
            options: vec![],
        }
    }

    pub fn validate(&mut self, player: &str) -> Result<()> {
        canonical(&mut self.focus_character);
        let fail = || Error::InvalidModelOutput("invalid Director interaction scope".into());
        if self.reason.trim().is_empty() {
            return Err(fail());
        }
        if self.mode == InteractionMode::NoOpportunity {
            return if self.focus_character.is_empty()
                && self.options.is_empty()
                && self.response_anchor.is_empty()
            {
                Ok(())
            } else {
                Err(fail())
            };
        }
        let people: BTreeSet<_> = crate::facets::catalog()
            .into_iter()
            .map(|d| d.character)
            .collect();
        if !people.contains(&self.focus_character)
            || self.focus_character == player
            || self.options.is_empty()
            || self.options.len() > 16
        {
            return Err(fail());
        }
        if self.mode == InteractionMode::Response
            && (self.options.len() != 1 || self.response_anchor.trim().is_empty())
        {
            return Err(fail());
        }
        if self.mode == InteractionMode::Initiative && !self.response_anchor.is_empty() {
            return Err(fail());
        }
        let mut seen = BTreeSet::new();
        for option in &mut self.options {
            for target in &mut option.targets {
                canonical(target);
            }
            option.targets.sort();
            let unique: BTreeSet<_> = option.targets.iter().collect();
            if option.basis.trim().is_empty()
                || unique.len() != option.targets.len()
                || option
                    .targets
                    .iter()
                    .any(|t| t == &self.focus_character || (t != player && !people.contains(t)))
                || !seen.insert((option.kind, option.targets.clone()))
            {
                return Err(fail());
            }
            let valid = match option.kind {
                InteractionKind::Solo => {
                    option.targets.is_empty() && self.mode != InteractionMode::Response
                }
                InteractionKind::Player => option.targets == [player],
                InteractionKind::Npc => option.targets.len() == 1 && option.targets[0] != player,
                InteractionKind::Group => option.targets.len() >= 2,
            };
            if !valid {
                return Err(fail());
            }
        }
        Ok(())
    }
}

pub fn select(plan: InteractionPlan) -> Option<InteractionSelection> {
    select_with_rng(plan, &mut rand::rng())
}

fn select_with_rng(plan: InteractionPlan, rng: &mut impl Rng) -> Option<InteractionSelection> {
    if plan.mode == InteractionMode::NoOpportunity {
        return None;
    }
    let kinds: Vec<_> = plan
        .options
        .iter()
        .map(|o| o.kind)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let (kind_roll, target_roll, available, selected_index) =
        if plan.mode == InteractionMode::Response {
            (None, None, vec![0], 0)
        } else {
            let k = rng.random_range(0..kinds.len());
            let available: Vec<_> = plan
                .options
                .iter()
                .enumerate()
                .filter_map(|(i, o)| (o.kind == kinds[k]).then_some(i))
                .collect();
            let t = rng.random_range(0..available.len());
            let selected = available[t];
            (Some(k), Some(t), available, selected)
        };
    Some(InteractionSelection {
        selected: plan.options[selected_index].clone(),
        plan,
        available_kinds: kinds,
        kind_roll,
        available_option_indices: available,
        target_roll,
        selected_index,
    })
}

impl InteractionSelection {
    /// Do not leak unselected proposals into Writer or audits as apparent facts.
    pub fn packet(&self) -> serde_json::Value {
        serde_json::json!({"mode":self.plan.mode,"focus_character":self.plan.focus_character,"response_anchor":self.plan.response_anchor,"kind":self.selected.kind,"targets":self.selected.targets,"basis":self.selected.basis})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    fn option(kind: InteractionKind, targets: &[&str]) -> InteractionOption {
        InteractionOption {
            kind,
            targets: targets.iter().map(|s| (*s).into()).collect(),
            basis: "current opportunity".into(),
        }
    }
    fn plan() -> InteractionPlan {
        InteractionPlan {
            mode: InteractionMode::Initiative,
            focus_character: "红豆".into(),
            reason: "test".into(),
            response_anchor: String::new(),
            options: vec![
                option(InteractionKind::Solo, &[]),
                option(InteractionKind::Player, &["嘉祥"]),
                option(InteractionKind::Npc, &["巧克力"]),
                option(InteractionKind::Npc, &["香草"]),
                option(InteractionKind::Npc, &["椰子"]),
                option(InteractionKind::Group, &["巧克力", "香草"]),
            ],
        }
    }
    #[test]
    fn response_reuses_exact_targets_without_a_roll() {
        let mut p = plan();
        p.mode = InteractionMode::Response;
        p.response_anchor = "巧克力与香草刚调侃红豆".into();
        p.options = vec![option(InteractionKind::Group, &["巧克力", "香草"])];
        p.validate("嘉祥").unwrap();
        let result = select(p).unwrap();
        assert!(result.kind_roll.is_none() && result.target_roll.is_none());
        assert_eq!(result.selected.targets.len(), 2);
        assert!(result.packet().get("options").is_none());
    }
    #[test]
    fn structural_validation_rejects_invalid_targets_and_modes() {
        let mut p = plan();
        p.validate("嘉祥").unwrap();
        for bad in [
            option(InteractionKind::Npc, &["嘉祥"]),
            option(InteractionKind::Player, &["椰子"]),
            option(InteractionKind::Solo, &["嘉祥"]),
            option(InteractionKind::Group, &["香草", "香草"]),
            option(InteractionKind::Npc, &["红豆"]),
            option(InteractionKind::Npc, &["不存在的人"]),
        ] {
            let mut p = plan();
            p.options = vec![bad];
            assert!(p.validate("嘉祥").is_err());
        }
        let mut p = plan();
        p.options.push(p.options[0].clone());
        assert!(p.validate("嘉祥").is_err());
        let mut p = plan();
        p.mode = InteractionMode::Response;
        assert!(p.validate("嘉祥").is_err());
        let mut p = InteractionPlan::none("none");
        p.validate("嘉祥").unwrap();
        assert!(select(p).is_none());
    }
    #[test]
    fn category_distribution_is_not_multiplied_by_candidate_count() {
        let mut p = plan();
        p.validate("嘉祥").unwrap();
        let mut rng = rand::rngs::StdRng::seed_from_u64(20_260_920);
        let mut counts = std::collections::BTreeMap::new();
        for _ in 0..12000 {
            let draw = select_with_rng(p.clone(), &mut rng).unwrap();
            *counts.entry(draw.selected.kind).or_insert(0) += 1;
            assert_eq!(
                draw.available_kinds[draw.kind_roll.unwrap()],
                draw.selected.kind
            );
            assert_eq!(
                draw.available_option_indices[draw.target_roll.unwrap()],
                draw.selected_index
            );
        }
        assert_eq!(counts.len(), 4);
        assert!(
            counts.values().all(|n| (2700..3300).contains(n)),
            "{counts:?}"
        );
        p.options.retain(|o| o.kind == InteractionKind::Npc);
        assert_eq!(
            select_with_rng(p, &mut rng).unwrap().selected.kind,
            InteractionKind::Npc
        );
    }
    #[test]
    fn legacy_facet_metadata_decodes_without_interaction() {
        let value = serde_json::json!({"plan":crate::facets::FacetPlan::none("legacy"),"selected":{"id":"红豆.cat_play","rating":1,"goal":"play","action":"act","reason":""},"definition":crate::facets::catalog().into_iter().find(|d|d.id=="红豆.cat_play").unwrap(),"weights":[],"raw_roll":0,"total_weight":1,"performed_directions":[],"misses_after":{}});
        let meta: crate::facets::FacetMetadata = serde_json::from_value(value).unwrap();
        assert!(meta.interaction.is_none());
    }
}
