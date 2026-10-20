//! Activity lengths as log-uniform distributions over a recognized plausible range.
use crate::domain::drama::topology::{Estimate, Span};
use crate::domain::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const SPANS: [Span; 5] = [
    Span::FewMinutes,
    Span::QuarterHour,
    Span::HalfHour,
    Span::Hour,
    Span::Hours,
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityTimeConfig {
    /// Lowest per-mille weight for approaching an NPC busy elsewhere or unable to act.
    pub approach_floor_permille: u32,
    /// Minutes each recognized span stands for as the shortest end of a range.
    pub shortest_minutes: BTreeMap<Span, f64>,
    /// Minutes each recognized span stands for as the longest end of a range.
    pub longest_minutes: BTreeMap<Span, f64>,
}

impl Default for ActivityTimeConfig {
    fn default() -> Self {
        let table = |minutes: [f64; 5]| SPANS.into_iter().zip(minutes).collect();
        Self {
            approach_floor_permille: 150,
            shortest_minutes: table([2.0, 10.0, 20.0, 45.0, 120.0]),
            longest_minutes: table([5.0, 20.0, 40.0, 90.0, 300.0]),
        }
    }
}

/// Range used for activities recognized before ranges existed and without any estimate.
const UNKNOWN: Estimate = Estimate {
    shortest: Span::FewMinutes,
    longest: Span::HalfHour,
};

impl ActivityTimeConfig {
    pub fn validate(&self) -> Result<()> {
        let increasing = |table: &BTreeMap<Span, f64>| {
            table.len() == SPANS.len()
                && SPANS
                    .iter()
                    .map(|s| table.get(s).copied().unwrap_or(f64::NAN))
                    .try_fold(0.0, |previous, m| {
                        (m.is_finite() && m > previous).then_some(m)
                    })
                    .is_some()
        };
        if self.approach_floor_permille > 1000
            || !increasing(&self.shortest_minutes)
            || !increasing(&self.longest_minutes)
            || SPANS
                .iter()
                .any(|s| self.shortest_minutes[s] >= self.longest_minutes[s])
        {
            return Err(Error::InvalidConfiguration(
                "activity_time needs a floor of at most 1000 and, for every span, positive minutes increasing with the span and shorter as the shortest end than as the longest".into(),
            ));
        }
        Ok(())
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
    pub fn leave_permille(&self, estimate: Option<Estimate>, t1: f64, t2: f64) -> u32 {
        let before = 1.0 - self.ended(estimate, t1);
        if before <= 0.0 {
            return 1000;
        }
        let hazard = 1.0 - (1.0 - self.ended(estimate, t2.max(t1))) / before;
        permille(hazard)
    }

    /// Per-mille weight for drawing an NPC whose activity has run `t` minutes as a counterpart.
    pub fn approach_permille(&self, estimate: Option<Estimate>, t: f64) -> u32 {
        permille(self.ended(estimate, t)).max(self.approach_floor_permille)
    }

    /// Whether an activity has run past its longest plausible length.
    pub fn overdue(&self, estimate: Option<Estimate>, minutes: f64) -> bool {
        minutes >= self.bounds(estimate).1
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
    let from = crate::domain::world::timestamp(from).ok()?;
    let to = crate::domain::world::timestamp(to).ok()?;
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
        assert_eq!(c.leave_permille(breakfast, 0.0, 3.0), 0);
        assert_eq!(c.leave_permille(breakfast, 3.0, 10.0), 0);
        assert_eq!(c.leave_permille(breakfast, 85.0, 95.0), 1000);
        assert!(c.overdue(breakfast, 90.0) && !c.overdue(breakfast, 89.0));
        // Log-uniform over 10..90: half have ended by the geometric midpoint, 30 minutes.
        assert_eq!(c.leave_permille(breakfast, 0.0, 30.0), 500);
    }

    #[test]
    fn wider_ranges_spread_the_same_interval_thinner() {
        let c = ActivityTimeConfig::default();
        let chat = range(FewMinutes, QuarterHour);
        let leaning = range(FewMinutes, Hour);
        assert!(c.leave_permille(leaning, 5.0, 8.0) < c.leave_permille(chat, 5.0, 8.0));
        // Later intervals of the same length are likelier to end.
        assert!(c.leave_permille(chat, 12.0, 15.0) > c.leave_permille(chat, 3.0, 6.0));
    }

    #[test]
    fn approach_weight_has_a_floor_and_rises_with_elapsed_time() {
        let c = ActivityTimeConfig::default();
        assert_eq!(c.approach_permille(range(Hour, Span::Hours), 0.0), 150);
        assert_eq!(
            c.approach_permille(range(FewMinutes, FewMinutes), 30.0),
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
}
