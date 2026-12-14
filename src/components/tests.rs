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
