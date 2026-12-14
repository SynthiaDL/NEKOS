use super::*;
fn roster() -> Vec<String> {
    ["任意甲", "任意乙", "任意丙"].map(String::from).to_vec()
}
fn config(pairs: &[(&str, &str)], share: f64) -> CounterpartSelectionConfig {
    CounterpartSelectionConfig::CorePartnerBias {
        partner_pairs: pairs
            .iter()
            .map(|(a, b)| [a.to_string(), b.to_string()])
            .collect(),
        include_player: true,
        core_share: share,
    }
}
#[test]
fn roster_validation_builds_bidirectional_non_story_lookup() {
    let checked = config(&[("任意乙", "任意甲")], 0.25)
        .check(&roster())
        .unwrap();
    assert_eq!(checked.partner("任意甲"), Some("任意乙"));
    assert_eq!(checked.partner("任意乙"), Some("任意甲"));
    assert_eq!(checked.partner("任意丙"), None);
    assert_eq!(checked.ratio(), Some((1, 4)));
    for pairs in [
        vec![("任意甲", "未知")],
        vec![("任意甲", "任意甲")],
        vec![("任意甲", "任意乙"), ("任意乙", "任意甲")],
        vec![("任意甲", "任意乙"), ("任意甲", "任意乙")],
        vec![("任意甲", "任意乙"), ("任意乙", "任意丙")],
    ] {
        assert!(config(&pairs, 0.25).check(&roster()).is_err(), "{pairs:?}");
    }
}
#[test]
fn share_is_exact_bounded_decimal_and_weights_cannot_overflow() {
    for share in [
        f64::NAN,
        f64::INFINITY,
        -0.1,
        0.0,
        1e-16,
        0.000_000_1,
        0.123_456_7,
        0.499_999_999_999_999_94,
        0.5,
        1.0,
    ] {
        assert!(config(&[], share).check(&roster()).is_err(), "{share}");
    }
    for (share, ratio) in [
        (0.000_001, (1, 1_000_000)),
        (0.1, (1, 10)),
        (0.3, (3, 10)),
        (0.499_999, (499_999, 1_000_000)),
    ] {
        assert_eq!(
            config(&[], share).check(&roster()).unwrap().ratio(),
            Some(ratio)
        );
    }
    let huge_roster = (0..3000).map(|n| format!("actor{n}")).collect::<Vec<_>>();
    assert!(config(&[], 0.000_001).check(&huge_roster).is_err());
}
#[test]
fn modes_require_only_their_real_fields() {
    for source in [
        r#"{"mode":"core_partner_bias","partner_pairs":[],"include_player":true}"#,
        r#"{"mode":"core_partner_bias","partner_pairs":[],"core_share":0.25}"#,
        r#"{"mode":"core_partner_bias","include_player":true,"core_share":0.25}"#,
        r#"{"mode":"uniform","include_player":false}"#,
        r#"{"mode":"uniform","partner_pairs":[]}"#,
        r#"{"mode":"uniform","core_share":0.25}"#,
        r#"{"mode":"unknown"}"#,
    ] {
        assert!(
            serde_json::from_str::<CounterpartSelectionConfig>(source).is_err(),
            "{source}"
        );
    }
    assert_eq!(
        serde_json::from_str::<CounterpartSelectionConfig>(r#"{"mode":"uniform"}"#).unwrap(),
        CounterpartSelectionConfig::Uniform {}
    );
}
