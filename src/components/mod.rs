//! Components own business models, rules, configuration and execution behind explicit contracts.
//! Workflows compose their operations and retain scheduling and gameplay commit boundaries.
pub mod context;
pub mod error;
pub mod expression_tasks;
pub mod options;
pub mod persistence;
pub mod planning;
pub mod prompt;
pub mod review;
pub mod scenes;
pub mod sessions;
pub mod turns;
pub mod writing;

#[cfg(test)]
mod test_config;

pub(crate) fn has_unique_elements<T: Ord>(values: &[T]) -> bool {
    values
        .iter()
        .collect::<std::collections::BTreeSet<_>>()
        .len()
        == values.len()
}

pub(crate) fn has_unique_trimmed_names(values: &[String]) -> bool {
    !values.is_empty()
        && values
            .iter()
            .all(|s| !s.is_empty() && s.trim() == s.as_str())
        && has_unique_elements(values)
}

#[cfg(test)]
mod tests {
    use super::{has_unique_elements, has_unique_trimmed_names};

    #[test]
    fn unique_and_trimmed_name_helpers_reject_empty_whitespace_and_duplicates() {
        assert!(has_unique_elements::<i32>(&[]));
        assert!(has_unique_elements(&[1, 2, 3]));
        assert!(!has_unique_elements(&[1, 2, 1]));

        assert!(!has_unique_trimmed_names(&[]));
        assert!(has_unique_trimmed_names(&["a".into(), "b".into()]));
        assert!(!has_unique_trimmed_names(&[String::new()]));
        assert!(!has_unique_trimmed_names(&["   ".into()]));
        assert!(!has_unique_trimmed_names(&[" a".into()]));
        assert!(!has_unique_trimmed_names(&["a ".into()]));
        assert!(!has_unique_trimmed_names(&["a".into(), "a".into()]));
    }
}
