use super::{Facet, Impact, InterventionConfig, invalid};
use crate::components::error::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DramaConfigData {
    #[serde(
        default,
        skip_serializing_if = "crate::components::planning::characterization::Config::is_disabled"
    )]
    characterizations: crate::components::planning::characterization::Config,
    #[serde(default)]
    event_designer: crate::components::planning::drama::events::CreativePlanningConfig,
    #[serde(default)]
    intervention: InterventionConfig,
    enabled: bool,
    facets: Vec<Facet>,
    turn_pressure: f64,
    minute_cap: f64,
    minutes_per_pressure: f64,
    probability_divisor: f64,
    actor_history_window: usize,
    facet_history_window: usize,
    cast_size_weights: [u32; 3],
}

/// Configuration transitions from editable input to an immutable roster-bound value.
/// Checked snapshots share immutable storage; editing requires dropping the roster proof.
/// ```compile_fail
/// use nekos::components::planning::drama::{DramaConfig, ConfigChecked};
/// fn edit(mut checked: DramaConfig<ConfigChecked>) { checked.intervention_mut(); }
/// ```
#[derive(Debug, Clone)]
pub struct DramaConfig<State = crate::contracts::state::Unchecked> {
    config: std::sync::Arc<DramaConfigData>,
    state: State,
}
#[derive(Debug, Clone)]
pub struct ConfigChecked {
    characters: std::sync::Arc<[String]>,
}
impl<State> Serialize for DramaConfig<State> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        self.config.serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for DramaConfig {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        DramaConfigData::deserialize(deserializer).map(Into::into)
    }
}
impl From<DramaConfigData> for DramaConfig {
    fn from(config: DramaConfigData) -> Self {
        Self {
            config: std::sync::Arc::new(config),
            state: crate::contracts::state::Unchecked,
        }
    }
}
impl DramaConfig<ConfigChecked> {
    /// Discard the roster-bound proof before editing configuration.
    pub fn into_unchecked(self) -> DramaConfig {
        DramaConfig {
            config: self.config,
            state: crate::contracts::state::Unchecked,
        }
    }
    pub fn characterizations(&self) -> &crate::components::planning::characterization::Config {
        &self.config.characterizations
    }
    pub fn event_designer(
        &self,
    ) -> &crate::components::planning::drama::events::CreativePlanningConfig {
        &self.config.event_designer
    }
    pub fn intervention(&self) -> &InterventionConfig {
        &self.config.intervention
    }
    pub fn enabled(&self) -> &bool {
        &self.config.enabled
    }
    pub fn facets(&self) -> &Vec<Facet> {
        &self.config.facets
    }
    pub fn turn_pressure(&self) -> &f64 {
        &self.config.turn_pressure
    }
    pub fn minute_cap(&self) -> &f64 {
        &self.config.minute_cap
    }
    pub fn minutes_per_pressure(&self) -> &f64 {
        &self.config.minutes_per_pressure
    }
    pub fn probability_divisor(&self) -> &f64 {
        &self.config.probability_divisor
    }
    pub fn actor_history_window(&self) -> &usize {
        &self.config.actor_history_window
    }
    pub fn facet_history_window(&self) -> &usize {
        &self.config.facet_history_window
    }
    pub fn cast_size_weights(&self) -> &[u32; 3] {
        &self.config.cast_size_weights
    }

    pub fn characters(&self) -> &[String] {
        &self.state.characters
    }
}
impl DramaConfig {
    #[expect(
        clippy::too_many_arguments,
        reason = "all independent configuration inputs are explicit"
    )]
    pub fn new(
        characterizations: crate::components::planning::characterization::Config,
        event_designer: crate::components::planning::drama::events::CreativePlanningConfig,
        intervention: InterventionConfig,
        enabled: bool,
        facets: Vec<Facet>,
        turn_pressure: f64,
        minute_cap: f64,
        minutes_per_pressure: f64,
        probability_divisor: f64,
        actor_history_window: usize,
        facet_history_window: usize,
        cast_size_weights: [u32; 3],
    ) -> Self {
        DramaConfigData {
            characterizations,
            event_designer,
            intervention,
            enabled,
            facets,
            turn_pressure,
            minute_cap,
            minutes_per_pressure,
            probability_divisor,
            actor_history_window,
            facet_history_window,
            cast_size_weights,
        }
        .into()
    }
    pub fn characterizations(&self) -> &crate::components::planning::characterization::Config {
        &self.config.characterizations
    }
    pub fn characterizations_mut(
        &mut self,
    ) -> &mut crate::components::planning::characterization::Config {
        &mut std::sync::Arc::make_mut(&mut self.config).characterizations
    }
    pub fn event_designer(
        &self,
    ) -> &crate::components::planning::drama::events::CreativePlanningConfig {
        &self.config.event_designer
    }
    pub fn event_designer_mut(
        &mut self,
    ) -> &mut crate::components::planning::drama::events::CreativePlanningConfig {
        &mut std::sync::Arc::make_mut(&mut self.config).event_designer
    }
    pub fn intervention(&self) -> &InterventionConfig {
        &self.config.intervention
    }
    pub fn intervention_mut(&mut self) -> &mut InterventionConfig {
        &mut std::sync::Arc::make_mut(&mut self.config).intervention
    }
    pub fn enabled(&self) -> &bool {
        &self.config.enabled
    }
    pub fn enabled_mut(&mut self) -> &mut bool {
        &mut std::sync::Arc::make_mut(&mut self.config).enabled
    }
    pub fn facets(&self) -> &Vec<Facet> {
        &self.config.facets
    }
    pub fn facets_mut(&mut self) -> &mut Vec<Facet> {
        &mut std::sync::Arc::make_mut(&mut self.config).facets
    }
    pub fn turn_pressure(&self) -> &f64 {
        &self.config.turn_pressure
    }
    pub fn turn_pressure_mut(&mut self) -> &mut f64 {
        &mut std::sync::Arc::make_mut(&mut self.config).turn_pressure
    }
    pub fn minute_cap(&self) -> &f64 {
        &self.config.minute_cap
    }
    pub fn minute_cap_mut(&mut self) -> &mut f64 {
        &mut std::sync::Arc::make_mut(&mut self.config).minute_cap
    }
    pub fn minutes_per_pressure(&self) -> &f64 {
        &self.config.minutes_per_pressure
    }
    pub fn minutes_per_pressure_mut(&mut self) -> &mut f64 {
        &mut std::sync::Arc::make_mut(&mut self.config).minutes_per_pressure
    }
    pub fn probability_divisor(&self) -> &f64 {
        &self.config.probability_divisor
    }
    pub fn probability_divisor_mut(&mut self) -> &mut f64 {
        &mut std::sync::Arc::make_mut(&mut self.config).probability_divisor
    }
    pub fn actor_history_window(&self) -> &usize {
        &self.config.actor_history_window
    }
    pub fn actor_history_window_mut(&mut self) -> &mut usize {
        &mut std::sync::Arc::make_mut(&mut self.config).actor_history_window
    }
    pub fn facet_history_window(&self) -> &usize {
        &self.config.facet_history_window
    }
    pub fn facet_history_window_mut(&mut self) -> &mut usize {
        &mut std::sync::Arc::make_mut(&mut self.config).facet_history_window
    }
    pub fn cast_size_weights(&self) -> &[u32; 3] {
        &self.config.cast_size_weights
    }
    pub fn cast_size_weights_mut(&mut self) -> &mut [u32; 3] {
        &mut std::sync::Arc::make_mut(&mut self.config).cast_size_weights
    }

    pub fn check(self, characters: &[String]) -> Result<DramaConfig<ConfigChecked>> {
        if characters.is_empty()
            || characters.iter().any(|c| c.trim().is_empty())
            || characters.iter().collect::<BTreeSet<_>>().len() != characters.len()
        {
            return Err(invalid("characters require unique nonempty names"));
        }
        self.config.validate(characters)?;
        Ok(DramaConfig {
            config: self.config,
            state: ConfigChecked {
                characters: characters.into(),
            },
        })
    }
}
impl DramaConfigData {
    fn validate(&self, characters: &[String]) -> Result<()> {
        self.characterizations.validate(&self.facets, characters)?;
        for c in [
            &self.event_designer.opening,
            &self.event_designer.setups,
            &self.event_designer.payoff,
            &self.event_designer.review,
            &self.event_designer.revision,
        ] {
            if c.candidate_count == 0
                || c.candidate_count > 20
                || c.recent_events == 0
                || c.recent_events > 1000
                || c.history_window == 0
                || c.history_window > 1000
                || c.timeout_seconds == 0
                || c.instructions.trim().is_empty()
            {
                return Err(invalid("invalid event designer function configuration"));
            }
        }
        if self.event_designer.review.candidate_count != 1
            || self.event_designer.revision.candidate_count != 1
        {
            return Err(invalid(
                "review and revision operate on exactly one selected opening",
            ));
        }
        self.intervention.validate()?;
        let gate = &self.intervention.activity_coupling;
        if gate.enabled {
            let unique: BTreeSet<_> = gate.verbal_facets.iter().collect();
            if gate.instructions.trim().is_empty()
                || unique.len() != gate.verbal_facets.len()
                || gate.verbal_facets.iter().any(|id| {
                    !self.facets.iter().any(|f| {
                        &f.id == id
                            && f.impact != Impact::MultiBeatOnly
                            && f.profiles.iter().any(|p| {
                                p.scale == crate::components::planning::drama::realization::Scale::SingleBeat
                            })
                    })
                })
            {
                return Err(invalid(
                    "invalid activity coupling instructions or verbal facet subset",
                ));
            }
        }
        if !self.turn_pressure.is_finite()
            || self.turn_pressure < 0.0
            || !self.minute_cap.is_finite()
            || self.minute_cap < 0.0
            || !self.minutes_per_pressure.is_finite()
            || self.minutes_per_pressure <= 0.0
            || !self.probability_divisor.is_finite()
            || self.probability_divisor <= 0.0
            || self.actor_history_window == 0
            || self.facet_history_window == 0
            || self.actor_history_window > 1000
            || self.facet_history_window > 1000
            || self
                .cast_size_weights
                .iter()
                .map(|v| u64::from(*v))
                .sum::<u64>()
                == 0
        {
            return Err(invalid("invalid sampling configuration"));
        }
        self.validate_facets(characters)
    }

    fn validate_facets(&self, characters: &[String]) -> Result<()> {
        let mut ids = BTreeSet::new();
        for f in &self.facets {
            let mut scales = BTreeMap::new();
            for p in &f.profiles {
                if (f.impact == Impact::MultiBeatOnly
                    && p.scale != crate::components::planning::drama::realization::Scale::MultiBeat)
                    || p.scale_weight == 0
                    || p.relation_weight == 0
                    || scales
                        .insert(p.scale, p.scale_weight)
                        .is_some_and(|w| w != p.scale_weight)
                    || matches!(&p.target, crate::components::planning::drama::realization::Target::Specific(name) if !characters.contains(name))
                {
                    return Err(invalid(
                        "invalid or inconsistent realization profile weights/target",
                    ));
                }
            }
            if f.id.trim().is_empty()
                || !ids.insert(&f.id)
                || f.characters.is_empty()
                || f.characters.iter().any(|c| !characters.contains(c))
                || f.profiles.is_empty()
                || f.description.trim().is_empty()
                || f.boundary.as_ref().is_some_and(|s| s.trim().is_empty())
            {
                return Err(invalid("invalid facet catalog or character"));
            }
        }
        if self.facets.is_empty() {
            return Err(invalid("empty facet catalog"));
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use super::super::tests::intervention_fixture;

    #[test]
    fn runtime_configuration_is_an_immutable_snapshot_with_stable_seed_serialization() {
        let (raw, _, actors) = intervention_fixture();
        let expected = serde_json::to_value(&raw).unwrap();
        let checked = raw.check(&actors).unwrap();
        let clone = checked.clone();
        assert!(std::sync::Arc::ptr_eq(&checked.config, &clone.config));
        let mut edited = clone.into_unchecked();
        assert!(std::sync::Arc::ptr_eq(&checked.config, &edited.config));
        *edited.turn_pressure_mut() += 10.0;
        assert!(!std::sync::Arc::ptr_eq(&checked.config, &edited.config));
        assert_eq!(serde_json::to_value(&checked).unwrap(), expected);
        assert_eq!(checked.characters(), actors);
        let rechecked = edited.clone().check(&actors).unwrap();
        assert_eq!(*rechecked.turn_pressure(), *checked.turn_pressure() + 10.0);
        assert_eq!(rechecked.characters(), checked.characters());
        assert!(edited.clone().check(&[]).is_err());
        let mut duplicate = actors.clone();
        duplicate.push(actors[0].clone());
        assert!(edited.clone().check(&duplicate).is_err());
        *edited.probability_divisor_mut() = 0.0;
        assert!(edited.check(&actors).is_err());
    }
}
