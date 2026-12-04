use super::{CastSizeWeights, Facet, Impact, InterventionConfig, invalid};
use crate::components::error::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DramaConfigData {
    #[serde(
        skip_serializing_if = "crate::components::planning::characterization::Config::is_disabled"
    )]
    characterizations: crate::components::planning::characterization::Config,
    event_designer: crate::components::planning::drama::events::CreativePlanningConfig,
    intervention: InterventionConfig,
    enabled: bool,
    facets: Vec<Facet>,
    turn_pressure: f64,
    minute_cap: f64,
    minutes_per_pressure: f64,
    probability_divisor: f64,
    cast_size_weights: CastSizeWeights,
    writer_contracts: super::brief::DramaWriterContracts,
}

/// Configuration transitions from editable input to an immutable roster-bound value.
/// Each value owns its configuration; editing requires dropping the roster proof.
/// ```compile_fail
/// use nekos::components::planning::drama::{DramaConfig, ConfigChecked};
/// fn edit(mut checked: DramaConfig<ConfigChecked>) { checked.intervention_mut(); }
/// ```
/// Checked transitions are available only through the owning contract.
/// ```compile_fail
/// use nekos::components::planning::drama::{DramaConfig, ConfigChecked};
/// fn change(mut config: DramaConfig<ConfigChecked>) { config.enabled = false; }
/// ```
/// ```compile_fail
/// use nekos::components::planning::drama::{DramaConfig, ConfigChecked};
/// fn recheck(config: DramaConfig<ConfigChecked>) { config.check(&[]); }
/// ```
#[derive(Debug, Clone)]
pub struct DramaConfig<State = nekos_contracts::state::Unchecked> {
    config: DramaConfigData,
    state: State,
}
#[derive(Debug, Clone)]
pub struct ConfigChecked {
    characters: Box<[String]>,
    counterpart_selection: super::CounterpartSelection,
    wish_partner_selection: Option<super::WishPartnerSelection>,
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
            config,
            state: nekos_contracts::state::Unchecked,
        }
    }
}
impl<State> DramaConfig<State> {
    pub fn characterizations(&self) -> &crate::components::planning::characterization::Config {
        &self.config.characterizations
    }
    pub fn characterization_preference_probability(&self) -> f64 {
        self.config
            .characterizations
            .characterization_preference_probability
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
    pub fn cast_size_weights(&self) -> &CastSizeWeights {
        &self.config.cast_size_weights
    }
    pub fn writer_contracts(&self) -> &super::brief::DramaWriterContracts {
        &self.config.writer_contracts
    }
}
impl DramaConfig<ConfigChecked> {
    /// Discard the roster-bound proof before editing configuration.
    pub fn into_unchecked(self) -> DramaConfig {
        DramaConfig {
            config: self.config,
            state: nekos_contracts::state::Unchecked,
        }
    }

    pub fn counterpart_selection(&self) -> &super::CounterpartSelection {
        &self.state.counterpart_selection
    }

    pub fn wish_partner_selection(&self) -> Option<&super::WishPartnerSelection> {
        self.state.wish_partner_selection.as_ref()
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
        cast_size_weights: CastSizeWeights,
        writer_contracts: super::brief::DramaWriterContracts,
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
            cast_size_weights,
            writer_contracts,
        }
        .into()
    }
    pub fn characterizations_mut(
        &mut self,
    ) -> &mut crate::components::planning::characterization::Config {
        &mut self.config.characterizations
    }
    pub fn characterization_preference_probability_mut(&mut self) -> &mut f64 {
        &mut self
            .config
            .characterizations
            .characterization_preference_probability
    }
    pub fn event_designer_mut(
        &mut self,
    ) -> &mut crate::components::planning::drama::events::CreativePlanningConfig {
        &mut self.config.event_designer
    }
    pub fn intervention_mut(&mut self) -> &mut InterventionConfig {
        &mut self.config.intervention
    }
    pub fn enabled_mut(&mut self) -> &mut bool {
        &mut self.config.enabled
    }
    pub fn facets_mut(&mut self) -> &mut Vec<Facet> {
        &mut self.config.facets
    }
    pub fn turn_pressure_mut(&mut self) -> &mut f64 {
        &mut self.config.turn_pressure
    }
    pub fn minute_cap_mut(&mut self) -> &mut f64 {
        &mut self.config.minute_cap
    }
    pub fn minutes_per_pressure_mut(&mut self) -> &mut f64 {
        &mut self.config.minutes_per_pressure
    }
    pub fn probability_divisor_mut(&mut self) -> &mut f64 {
        &mut self.config.probability_divisor
    }
    pub fn cast_size_weights_mut(&mut self) -> &mut CastSizeWeights {
        &mut self.config.cast_size_weights
    }
    pub fn writer_contracts_mut(&mut self) -> &mut super::brief::DramaWriterContracts {
        &mut self.config.writer_contracts
    }

    pub fn check(self, characters: &[String]) -> Result<DramaConfig<ConfigChecked>> {
        if !crate::components::has_unique_trimmed_names(characters) {
            return Err(invalid("characters require unique nonempty names"));
        }
        self.config.validate(characters)?;
        let counterpart_selection = self
            .config
            .intervention
            .counterpart_selection
            .check(characters)?;
        let wish_partner_selection = if self.config.event_designer.wish.enabled {
            Some(
                self.config
                    .event_designer
                    .wish
                    .partner_selection
                    .check(characters)?,
            )
        } else {
            None
        };
        Ok(DramaConfig {
            config: self.config,
            state: ConfigChecked {
                characters: characters.into(),
                counterpart_selection,
                wish_partner_selection,
            },
        })
    }
}
impl DramaConfigData {
    fn validate(&self, characters: &[String]) -> Result<()> {
        if self.enabled {
            self.writer_contracts.validate()?;
        }
        self.characterizations.validate(&self.facets, characters)?;
        self.event_designer.facet_comedy.validate()?;
        self.event_designer.reactive_comedy.validate()?;
        self.event_designer.comedy_escalation.validate()?;
        self.event_designer.environment.validate()?;
        self.event_designer.wish.validate()?;
        self.event_designer.payoff.validate()?;
        let check_step = |history: crate::components::context::HistoryPolicy,
                          timeout: u64,
                          instructions: &str,
                          require_instructions: bool| {
            if !history.is_valid()
                || timeout == 0
                || (require_instructions && instructions.trim().is_empty())
            {
                Err(invalid("invalid event designer function configuration"))
            } else {
                Ok(())
            }
        };
        let c = &self.event_designer.comedy;
        if c.candidate_count == 0 || c.candidate_count > 20 {
            return Err(invalid("invalid event designer function configuration"));
        }
        check_step(
            c.history,
            c.timeout_seconds,
            &c.instructions,
            self.event_designer.facet_comedy.enabled,
        )?;
        self.event_designer.setups.validate()?;
        let comedy_review_active = self.event_designer.comedy_review_enabled
            && (self.event_designer.facet_comedy.enabled
                || self.event_designer.reactive_comedy.enabled
                || self.event_designer.comedy_escalation.enabled);
        for step in [
            &self.event_designer.comedy_review,
            &self.event_designer.comedy_revision,
        ] {
            check_step(
                step.history,
                step.timeout_seconds,
                &step.instructions,
                comedy_review_active,
            )?;
        }
        self.intervention.validate()?;
        let gate = &self.intervention.activity_coupling;
        if gate.enabled
            && (gate.instructions.trim().is_empty()
                || !crate::components::has_unique_elements(&gate.strong_coupling_allowed_facets)
                || gate.strong_coupling_allowed_facets.iter().any(|id| {
                    !self.facets.iter().any(|f| {
                        &f.id == id
                            && f.impact != Impact::MultiBeatOnly
                            && f.profiles.iter().any(|p| {
                                p.scale
                                    == crate::components::planning::drama::realization::Scale::SingleBeat
                            })
                    })
                }))
        {
            return Err(invalid(
                "invalid activity coupling instructions or allowed facet subset",
            ));
        }
        if !self.turn_pressure.is_finite()
            || self.turn_pressure < 0.0
            || !self.minute_cap.is_finite()
            || self.minute_cap < 0.0
            || !self.minutes_per_pressure.is_finite()
            || self.minutes_per_pressure <= 0.0
            || !self.probability_divisor.is_finite()
            || self.probability_divisor <= 0.0
            || self.cast_size_weights.sum() == 0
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
        let mut edited = clone.into_unchecked();
        *edited.turn_pressure_mut() += 10.0;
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
