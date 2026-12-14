use super::*;
use Span::{FewMinutes, Hour, QuarterHour};

fn test_time_config() -> ActivityTimeConfig {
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
    ActivityTimeConfig::new(150, 1.0, 0.5, shortest_minutes, longest_minutes).unwrap()
}

fn range(shortest: Span, longest: Span) -> Estimate {
    Estimate { shortest, longest }
}

#[test]
fn nothing_ends_before_the_shortest_and_everything_after_the_longest() {
    let c = test_time_config();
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
    let c = test_time_config();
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
    let c = test_time_config();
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
    let mut c = test_time_config();
    assert!(c.validate().is_ok());
    c.shortest_minutes.insert(QuarterHour, 1.0);
    assert!(c.validate().is_err());
    let mut c = test_time_config();
    c.shortest_minutes.insert(FewMinutes, 5.0);
    assert!(c.validate().is_err());
}

#[test]
fn deserialization_rejects_missing_spans_and_preserves_the_wire_shape() {
    let config = test_time_config();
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

    let mut c = test_time_config();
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
    let base = serde_json::to_value(test_time_config()).unwrap();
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
            ..test_time_config()
        };
        assert!(c.validate().is_err());
        c.player_activity_release_rate = 0.5;
        c.ordinary_activity_release_rate = rate;
        assert!(c.validate().is_err());
    }
}
