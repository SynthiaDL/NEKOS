use super::*;
#[test]
fn file_selection_is_explicit_and_old_role_flags_are_rejected() {
    assert_eq!(
        Args::try_parse_from(["nekos", "--config", "chosen.toml"])
            .unwrap()
            .config,
        PathBuf::from("chosen.toml")
    );
    assert!(
        Args::try_parse_from(["nekos", "--config", "chosen.toml", "--writer-model", "old"])
            .is_err()
    );
}
