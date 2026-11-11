use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    #[serde(default)]
    pub cache_write_input_tokens: u64,
    /// Provider-reported total output, including hidden reasoning tokens.
    pub output_tokens: u64,
    /// Output tokens represented by the returned candidate/text rather than hidden reasoning.
    #[serde(default)]
    pub visible_output_tokens: u64,
    /// Hidden reasoning/thinking tokens reported by the provider.
    #[serde(default)]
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
    fn usage_from_old_records_defaults_new_output_details() {
        let usage: Usage = serde_json::from_str(
            r#"{
                "input_tokens": 10,
                "cached_input_tokens": 5,
                "output_tokens": 4,
                "total_tokens": 14
            }"#,
        )
        .unwrap();

        assert_eq!(usage.output_tokens, 4);
        assert_eq!(usage.visible_output_tokens, 0);
        assert_eq!(usage.reasoning_tokens, 0);
    }
}
