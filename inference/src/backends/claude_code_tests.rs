use super::missing_conversation;
#[test]
fn only_specific_missing_session_diagnostics_allow_recovery() {
    assert!(missing_conversation(
        "No conversation found with session ID: wanted",
        "wanted"
    ));
    assert!(missing_conversation(
        r#"["No conversation found with session ID: wanted"]"#,
        "wanted"
    ));
    assert!(!missing_conversation(
        "No conversation found with session ID: other",
        "wanted"
    ));
    assert!(!missing_conversation(
        "conversation failed: model not found",
        "wanted"
    ));
    assert!(!missing_conversation(
        "conversation not found in tool output: continue generating",
        "wanted"
    ));
}
