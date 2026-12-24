//! Explicit sampling policy; configured pairs carry no family or story semantics.
use super::invalid;
use crate::components::error::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum CounterpartSelectionConfig<Pairs = Vec<[String; 2]>> {
    Uniform {},
    CorePartnerBias {
        partner_pairs: Pairs,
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
pub enum WishPartnerSelectionConfig<Pairs = Vec<[String; 2]>> {
    Uniform {
        include_player: bool,
        allow_solo: bool,
    },
    CorePartnerBias {
        partner_pairs: Pairs,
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
#[path = "counterpart_selection_tests.rs"]
mod tests;
