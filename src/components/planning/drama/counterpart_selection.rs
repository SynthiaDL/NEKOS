//! Explicit sampling policy; configured pairs carry no family or story semantics.
use super::invalid;
use crate::components::error::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum CounterpartSelectionConfig {
    Uniform {},
    CorePartnerBias {
        partner_pairs: Vec<[String; 2]>,
        include_player: bool,
        core_share: f64,
    },
}

/// Immutable roster-validated lookup and exact integer sampling ratio.
#[derive(Debug, Clone)]
pub struct CounterpartSelection {
    partners: BTreeMap<String, String>,
    include_player: bool,
    ratio: Option<(u64, u64)>,
}
fn validate_core_share(core_share: f64) -> Result<u64> {
    // Decimal millionths keep all weights bounded and make 0.25 exactly 1/4.
    let units = core_share * 1_000_000.0;
    if !core_share.is_finite()
        || core_share <= 0.0
        || core_share >= 0.5
        || !(1.0..=499_999.0).contains(&units.round())
        || (units - units.round()).abs() > 1e-8
    {
        return Err(invalid(
            "counterpart_selection.core_share must be finite, strictly between 0 and 0.5, with at most six decimal places",
        ));
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "rounded finite integer is validated within 1..=499999 above"
    )]
    Ok(units.round() as u64)
}

impl CounterpartSelectionConfig {
    pub(crate) fn validate_static(&self) -> Result<()> {
        if let Self::CorePartnerBias { core_share, .. } = self {
            validate_core_share(*core_share)?;
        }
        Ok(())
    }

    pub fn check(&self, characters: &[String]) -> Result<CounterpartSelection> {
        let mut partners = BTreeMap::new();
        let mut include = false;
        let mut ratio = None;
        if let Self::CorePartnerBias {
            partner_pairs,
            include_player,
            core_share,
        } = self
        {
            let numerator = validate_core_share(*core_share)?;
            for [a, b] in partner_pairs {
                if a == b
                    || !characters.contains(a)
                    || !characters.contains(b)
                    || partners.contains_key(a)
                    || partners.contains_key(b)
                {
                    return Err(invalid(
                        "counterpart_selection.partner_pairs require roster members, no self-pairs, duplicate pairs or multiple partners",
                    ));
                }
                partners.insert(a.clone(), b.clone());
                partners.insert(b.clone(), a.clone());
            }
            let mut a = numerator;
            let mut b = 1_000_000;
            while b != 0 {
                (a, b) = (b, a % b);
            }
            let denominator = 1_000_000 / a;
            // At most roster + current player + Solo options, with per-mille busy scaling.
            // Bound the complete draw sum as well as each individual weight.
            let options = characters.len() as u128 + 2;
            if options
                .saturating_pow(3)
                .saturating_mul(u128::from(denominator))
                .saturating_mul(1000)
                > u128::from(u64::MAX)
            {
                return Err(invalid(
                    "counterpart_selection roster and core_share exceed integer sampling capacity",
                ));
            }
            ratio = Some((numerator / a, denominator));
            include = *include_player;
        }
        Ok(CounterpartSelection {
            partners,
            include_player: include,
            ratio,
        })
    }
}
impl CounterpartSelection {
    pub fn partner(&self, actor: &str) -> Option<&str> {
        self.partners.get(actor).map(String::as_str)
    }
    pub(crate) fn ratio(&self) -> Option<(u64, u64)> {
        self.ratio
    }
    pub(crate) fn includes_player(&self) -> bool {
        self.include_player
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum WishPartnerSelectionConfig {
    Uniform {
        include_player: bool,
        allow_solo: bool,
    },
    CorePartnerBias {
        partner_pairs: Vec<[String; 2]>,
        include_player: bool,
        core_share: f64,
        allow_solo: bool,
    },
}

#[derive(Debug, Clone)]
pub struct WishPartnerSelection {
    inner: CounterpartSelection,
    include_player: bool,
    allow_solo: bool,
}

impl WishPartnerSelectionConfig {
    pub(crate) fn validate_static(&self) -> Result<()> {
        if let Self::CorePartnerBias { core_share, .. } = self {
            validate_core_share(*core_share)?;
        }
        Ok(())
    }

    pub fn check(&self, characters: &[String]) -> Result<WishPartnerSelection> {
        let (delegate, include_player, allow_solo) = match self {
            Self::Uniform {
                include_player,
                allow_solo,
            } => (
                CounterpartSelectionConfig::Uniform {},
                *include_player,
                *allow_solo,
            ),
            Self::CorePartnerBias {
                partner_pairs,
                include_player,
                core_share,
                allow_solo,
            } => (
                CounterpartSelectionConfig::CorePartnerBias {
                    partner_pairs: partner_pairs.clone(),
                    include_player: *include_player,
                    core_share: *core_share,
                },
                *include_player,
                *allow_solo,
            ),
        };
        if !include_player && !allow_solo && characters.len() < 2 {
            return Err(invalid(
                "wish.partner_selection requires at least one available partner option",
            ));
        }
        let inner = delegate.check(characters)?;
        Ok(WishPartnerSelection {
            inner,
            include_player,
            allow_solo,
        })
    }
}

impl WishPartnerSelection {
    pub(crate) fn policy(&self) -> &CounterpartSelection {
        &self.inner
    }
    pub(crate) fn includes_player(&self) -> bool {
        self.include_player
    }
    pub(crate) fn allow_solo(&self) -> bool {
        self.allow_solo
    }
}

#[cfg(test)]
mod tests {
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
}
