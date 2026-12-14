//! Activity lengths as log-uniform distributions over a recognized plausible range.
use crate::components::error::Error;
use crate::components::error::Result;
use crate::components::planning::drama::activity::Estimate;
use crate::components::planning::drama::activity::Span;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use strum::VariantArray;

/// Explicit timing scope; scenes never inherit concrete-activity release rates.
#[derive(Debug, Clone, Copy)]
pub enum ReleaseScope {
    OrdinaryActivity,
    PlayerActivity,
    Scene,
}
impl ReleaseScope {
    pub fn activity(participants: &[String], player: &str) -> Self {
        if participants.iter().any(|p| p == player) {
            Self::PlayerActivity
        } else {
            Self::OrdinaryActivity
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(try_from = "ActivityTimeFields")]
pub struct ActivityTimeConfig {
    /// Lowest per-mille weight for approaching an NPC busy elsewhere or unable to act.
    approach_floor_permille: u32,
    ordinary_activity_release_rate: f64,
    player_activity_release_rate: f64,
    /// Minutes each recognized span stands for as the shortest end of a range.
    shortest_minutes: BTreeMap<Span, f64>,
    /// Minutes each recognized span stands for as the longest end of a range.
    longest_minutes: BTreeMap<Span, f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActivityTimeFields {
    approach_floor_permille: u32,
    ordinary_activity_release_rate: f64,
    player_activity_release_rate: f64,
    shortest_minutes: BTreeMap<Span, f64>,
    longest_minutes: BTreeMap<Span, f64>,
}
impl TryFrom<ActivityTimeFields> for ActivityTimeConfig {
    type Error = Error;
    fn try_from(fields: ActivityTimeFields) -> Result<Self> {
        Self::new(
            fields.approach_floor_permille,
            fields.ordinary_activity_release_rate,
            fields.player_activity_release_rate,
            fields.shortest_minutes,
            fields.longest_minutes,
        )
    }
}

impl ActivityTimeConfig {
    pub fn new(
        approach_floor_permille: u32,
        ordinary_activity_release_rate: f64,
        player_activity_release_rate: f64,
        shortest_minutes: BTreeMap<Span, f64>,
        longest_minutes: BTreeMap<Span, f64>,
    ) -> Result<Self> {
        let config = Self {
            approach_floor_permille,
            ordinary_activity_release_rate,
            player_activity_release_rate,
            shortest_minutes,
            longest_minutes,
        };
        config.validate()?;
        Ok(config)
    }
    pub fn approach_floor_permille(&self) -> u32 {
        self.approach_floor_permille
    }
    fn validate(&self) -> Result<()> {
        let increasing = |table: &BTreeMap<Span, f64>| {
            table.len() == Span::VARIANTS.len()
                && Span::VARIANTS
                    .iter()
                    .map(|s| table.get(s).copied().unwrap_or(f64::NAN))
                    .try_fold(0.0, |previous, m| {
                        (m.is_finite() && m > previous).then_some(m)
                    })
                    .is_some()
        };
        if ![
            self.ordinary_activity_release_rate,
            self.player_activity_release_rate,
        ]
        .iter()
        .all(|r| r.is_finite() && *r > 0.0)
            || self.approach_floor_permille > 1000
            || !increasing(&self.shortest_minutes)
            || !increasing(&self.longest_minutes)
            || Span::VARIANTS
                .iter()
                .any(|s| self.shortest_minutes[s] >= self.longest_minutes[s])
        {
            return Err(Error::InvalidConfiguration(
                "activity_time needs finite positive independent release rates, a floor of at most 1000 and, for every span, positive minutes increasing with the span and shorter as the shortest end than as the longest".into(),
            ));
        }
        Ok(())
    }

    fn rate(&self, scope: ReleaseScope) -> f64 {
        match scope {
            ReleaseScope::OrdinaryActivity => self.ordinary_activity_release_rate,
            ReleaseScope::PlayerActivity => self.player_activity_release_rate,
            ReleaseScope::Scene => 1.0,
        }
    }

    /// Plausible range in minutes.
    pub fn bounds(&self, estimate: Estimate) -> (f64, f64) {
        (
            self.shortest_minutes[&estimate.shortest],
            self.longest_minutes[&estimate.longest],
        )
    }

    /// Chance an activity has ended `minutes` after it began: none before the shortest
    /// plausible length, certain after the longest, log-uniform in between.
    fn ended(&self, estimate: Estimate, minutes: f64) -> f64 {
        let (shortest, longest) = self.bounds(estimate);
        if minutes <= shortest {
            0.0
        } else if minutes >= longest {
            1.0
        } else {
            (minutes / shortest).ln() / (longest / shortest).ln()
        }
    }

    /// Per-mille chance that an activity still running `t1` minutes after it began ends by `t2`.
    pub fn leave_permille(
        &self,
        estimate: Estimate,
        previous_elapsed_minutes: f64,
        current_elapsed_minutes: f64,
        scope: ReleaseScope,
    ) -> u32 {
        let before = 1.0 - self.ended(estimate, previous_elapsed_minutes);
        if before <= 0.0 {
            return 1000;
        }
        let survival_ratio = ((1.0
            - self.ended(
                estimate,
                current_elapsed_minutes.max(previous_elapsed_minutes),
            ))
            / before)
            .clamp(0.0, 1.0);
        permille(1.0 - survival_ratio.powf(self.rate(scope)))
    }

    /// Per-mille weight for drawing an NPC whose activity has run `t` minutes as a counterpart.
    pub fn approach_permille(
        &self,
        estimate: Estimate,
        elapsed_minutes: f64,
        scope: ReleaseScope,
    ) -> u32 {
        let released = 1.0 - (1.0 - self.ended(estimate, elapsed_minutes)).powf(self.rate(scope));
        permille(released).max(self.approach_floor_permille)
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the probability is clamped to 0..=1, scaled to 0..=1000 and explicitly rounded"
)]
fn permille(probability: f64) -> u32 {
    (probability.clamp(0.0, 1.0) * 1000.0).round() as u32
}

/// Minutes from `from` to `to`, or `None` if either is not RFC3339.
pub fn minutes_between(from: &str, to: &str) -> Option<f64> {
    let from = crate::components::turns::time::timestamp(from).ok()?;
    let to = crate::components::turns::time::timestamp(to).ok()?;
    Some((to - from).as_seconds_f64() / 60.0)
}

#[cfg(test)]
#[path = "time_tests.rs"]
mod tests;
