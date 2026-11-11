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

#[cfg(test)]
impl Default for ActivityTimeConfig {
    fn default() -> Self {
        let (shortest_minutes, longest_minutes) = Span::VARIANTS
            .iter()
            .map(|&span| {
                let (shortest, longest) = match span {
                    Span::FewMinutes => (2.0, 5.0),
                    Span::QuarterHour => (10.0, 20.0),
                    Span::HalfHour => (20.0, 40.0),
                    Span::Hour => (45.0, 90.0),
                    Span::Hours => (120.0, 300.0),
                };
                ((span, shortest), (span, longest))
            })
            .unzip();
        Self {
            approach_floor_permille: 150,
            ordinary_activity_release_rate: 1.0,
            player_activity_release_rate: 0.5,
            shortest_minutes,
            longest_minutes,
        }
    }
}

/// Range used for activities recognized before ranges existed and without any estimate.
const UNKNOWN: Estimate = Estimate {
    shortest: Span::FewMinutes,
    longest: Span::HalfHour,
};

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
    pub fn bounds(&self, estimate: Option<Estimate>) -> (f64, f64) {
        let e = estimate.unwrap_or(UNKNOWN);
        (
            self.shortest_minutes[&e.shortest],
            self.longest_minutes[&e.longest],
        )
    }

    /// Chance an activity has ended `minutes` after it began: none before the shortest
    /// plausible length, certain after the longest, log-uniform in between.
    fn ended(&self, estimate: Option<Estimate>, minutes: f64) -> f64 {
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
        estimate: Option<Estimate>,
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
        estimate: Option<Estimate>,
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
mod tests {
    use super::*;
    use Span::{FewMinutes, Hour, QuarterHour};

    #[allow(clippy::unnecessary_wraps)]
    fn range(shortest: Span, longest: Span) -> Option<Estimate> {
        Some(Estimate { shortest, longest })
    }

    #[test]
    fn nothing_ends_before_the_shortest_and_everything_after_the_longest() {
        let c = ActivityTimeConfig::default();
        let breakfast = range(QuarterHour, Hour);
        assert_eq!(
            c.leave_permille(breakfast, 0.0, 3.0, ReleaseScope::Scene),
            0
        );
        assert_eq!(
            c.leave_permille(breakfast, 3.0, 10.0, ReleaseScope::Scene),
            0
        );
        assert_eq!(
            c.leave_permille(breakfast, 85.0, 95.0, ReleaseScope::Scene),
            1000
        );
        // Log-uniform over 10..90: half have ended by the geometric midpoint, 30 minutes.
        assert_eq!(
            c.leave_permille(breakfast, 0.0, 30.0, ReleaseScope::Scene),
            500
        );
    }

    #[test]
    fn wider_ranges_spread_the_same_interval_thinner() {
        let c = ActivityTimeConfig::default();
        let chat = range(FewMinutes, QuarterHour);
        let leaning = range(FewMinutes, Hour);
        assert!(
            c.leave_permille(leaning, 5.0, 8.0, ReleaseScope::Scene)
                < c.leave_permille(chat, 5.0, 8.0, ReleaseScope::Scene)
        );
        // Later intervals of the same length are likelier to end.
        assert!(
            c.leave_permille(chat, 12.0, 15.0, ReleaseScope::Scene)
                > c.leave_permille(chat, 3.0, 6.0, ReleaseScope::Scene)
        );
    }

    #[test]
    fn approach_weight_has_a_floor_and_rises_with_elapsed_time() {
        let c = ActivityTimeConfig::default();
        assert_eq!(
            c.approach_permille(range(Hour, Span::Hours), 0.0, ReleaseScope::Scene),
            150
        );
        assert_eq!(
            c.approach_permille(range(FewMinutes, FewMinutes), 30.0, ReleaseScope::Scene),
            1000
        );
    }

    #[test]
    fn tables_must_increase_and_keep_shortest_below_longest() {
        let mut c = ActivityTimeConfig::default();
        assert!(c.validate().is_ok());
        c.shortest_minutes.insert(QuarterHour, 1.0);
        assert!(c.validate().is_err());
        let mut c = ActivityTimeConfig::default();
        c.shortest_minutes.insert(FewMinutes, 5.0);
        assert!(c.validate().is_err());
    }

    #[test]
    fn deserialization_rejects_missing_spans_and_preserves_the_wire_shape() {
        let config = ActivityTimeConfig::default();
        let value = serde_json::to_value(&config).unwrap();
        let decoded: ActivityTimeConfig = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), value);
        let mut missing = value.clone();
        missing["shortest_minutes"].as_object_mut().unwrap().clear();
        assert!(serde_json::from_value::<ActivityTimeConfig>(missing).is_err());
        let mut invalid = value;
        invalid["approach_floor_permille"] = serde_json::json!(1001);
        assert!(serde_json::from_value::<ActivityTimeConfig>(invalid).is_err());
    }
    #[test]
    fn release_rates_are_independent_and_preserve_time_boundaries() {
        use ReleaseScope::{OrdinaryActivity, PlayerActivity, Scene};

        let mut c = ActivityTimeConfig::default();
        let span = range(QuarterHour, Hour);
        assert_eq!(c.leave_permille(span, 0.0, 30.0, OrdinaryActivity), 500);
        assert_eq!(c.leave_permille(span, 0.0, 30.0, PlayerActivity), 293);
        for scope in [OrdinaryActivity, PlayerActivity, Scene] {
            assert_eq!(c.leave_permille(span, 0.0, 10.0, scope), 0);
            assert_eq!(c.leave_permille(span, 30.0, 30.0, scope), 0);
            assert_eq!(c.leave_permille(span, 30.0, 90.0, scope), 1000);
            assert_eq!(c.leave_permille(span, 90.0, 90.0, scope), 1000);
        }
        c.ordinary_activity_release_rate = 2.0;
        assert_eq!(c.leave_permille(span, 0.0, 30.0, OrdinaryActivity), 750);
        assert_eq!(c.leave_permille(span, 0.0, 30.0, PlayerActivity), 293);
        assert_eq!(c.leave_permille(span, 0.0, 30.0, Scene), 500);
        assert_eq!(c.approach_permille(span, 30.0, PlayerActivity), 293);
        assert_eq!(c.approach_permille(span, 30.0, OrdinaryActivity), 750);
        assert_eq!(c.approach_permille(span, 30.0, Scene), 500);
        assert_eq!(c.approach_permille(span, 1.0, PlayerActivity), 150);
        // Conditional survival composes across steps, up to final per-mille rounding.
        let survival =
            |a, b| 1.0 - f64::from(c.leave_permille(span, a, b, PlayerActivity)) / 1000.0;
        assert!((survival(0.0, 20.0) * survival(20.0, 60.0) - survival(0.0, 60.0)).abs() < 0.002);
    }

    #[test]
    fn rates_are_required_finite_and_positive() {
        let base = serde_json::to_value(ActivityTimeConfig::default()).unwrap();
        for key in [
            "ordinary_activity_release_rate",
            "player_activity_release_rate",
        ] {
            let mut missing = base.clone();
            missing.as_object_mut().unwrap().remove(key);
            assert!(serde_json::from_value::<ActivityTimeConfig>(missing).is_err());
            for rate in [0.0, -0.5] {
                let mut invalid = base.clone();
                invalid[key] = serde_json::json!(rate);
                assert!(serde_json::from_value::<ActivityTimeConfig>(invalid).is_err());
            }
        }
        for rate in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut c = ActivityTimeConfig {
                player_activity_release_rate: rate,
                ..ActivityTimeConfig::default()
            };
            assert!(c.validate().is_err());
            c.player_activity_release_rate = 0.5;
            c.ordinary_activity_release_rate = rate;
            assert!(c.validate().is_err());
        }
    }
}
