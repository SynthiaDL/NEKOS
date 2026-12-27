use super::*;

#[test]
fn check_uses_complete_default_list_and_explicit_paths_replace_it() {
    let cli = Cli::try_parse_from(["evidence", "check"]).unwrap();
    assert_eq!(
        cli.markdown_path,
        EVIDENCE_MARKDOWN_PATHS
            .iter()
            .map(PathBuf::from)
            .collect::<Vec<_>>()
    );
    let cli = Cli::try_parse_from([
        "evidence",
        "--markdown-path",
        "a.md",
        "--markdown-path",
        "b.md",
        "check",
    ])
    .unwrap();
    assert_eq!(
        cli.markdown_path,
        vec![PathBuf::from("a.md"), PathBuf::from("b.md")]
    );
}
