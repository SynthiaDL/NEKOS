use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Usage {
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub cache_write_input_tokens: u64,
    /// Provider-reported total output, including hidden reasoning tokens.
    pub output_tokens: u64,
    /// Output tokens represented by the returned candidate/text rather than hidden reasoning.
    pub visible_output_tokens: u64,
    /// Hidden reasoning/thinking tokens reported by the provider.
    pub reasoning_tokens: u64,
    pub total_tokens: u64,
}

impl Usage {
    pub const ZERO: Self = Self {
        input_tokens: 0,
        cached_input_tokens: 0,
        cache_write_input_tokens: 0,
        output_tokens: 0,
        visible_output_tokens: 0,
        reasoning_tokens: 0,
        total_tokens: 0,
    };
}

impl std::ops::AddAssign<&Self> for Usage {
    fn add_assign(&mut self, other: &Self) {
        self.input_tokens += other.input_tokens;
        self.cached_input_tokens += other.cached_input_tokens;
        self.cache_write_input_tokens += other.cache_write_input_tokens;
        self.output_tokens += other.output_tokens;
        self.visible_output_tokens += other.visible_output_tokens;
        self.reasoning_tokens += other.reasoning_tokens;
        self.total_tokens += other.total_tokens;
    }
}
impl<'a> std::iter::Sum<&'a Self> for Usage {
    fn sum<I: Iterator<Item = &'a Self>>(values: I) -> Self {
        values.fold(Self::ZERO, |mut total, value| {
            total += value;
            total
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Usage;

    #[test]
    fn usage_rejects_incomplete_persistent_records() {
        assert!(
            serde_json::from_str::<Usage>(
                r#"{"input_tokens":10,"cached_input_tokens":5,"output_tokens":4,"total_tokens":14}"#
            )
            .is_err()
        );
        let usage = Usage::ZERO;
        assert_eq!(
            serde_json::from_str::<Usage>(&serde_json::to_string(&usage).unwrap()).unwrap(),
            usage
        );
        for field in [
            "cache_write_input_tokens",
            "visible_output_tokens",
            "reasoning_tokens",
        ] {
            let mut incomplete = serde_json::to_value(&usage).unwrap();
            incomplete.as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<Usage>(incomplete).is_err(),
                "{field}"
            );
        }

        let mut with_unknown = serde_json::to_value(&usage).unwrap();
        with_unknown
            .as_object_mut()
            .unwrap()
            .insert("extra_field".into(), serde_json::json!(1));
        assert!(serde_json::from_value::<Usage>(with_unknown).is_err());
    }
}
