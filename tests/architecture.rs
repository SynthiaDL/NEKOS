//! Dependency checks keep new workflow/business features out of infrastructure implementations.
#[test]
fn infrastructure_has_no_gameplay_or_role_adapter_dependencies() {
    let sources = [
        ("llm", include_str!("../src/inference/types.rs")),
        ("inference", include_str!("../src/inference/mod.rs")),
        ("cli", include_str!("../src/inference/backends/cli.rs")),
        (
            "claude",
            include_str!("../src/inference/backends/claude_code.rs"),
        ),
        (
            "antigravity",
            include_str!("../src/inference/backends/antigravity.rs"),
        ),
        (
            "codex",
            include_str!("../src/inference/backends/codex_app_server.rs"),
        ),
        ("http", include_str!("../src/inference/backends/http.rs")),
        ("storage", include_str!("../src/storage/mod.rs")),
        ("commit", include_str!("../src/storage/commit.rs")),
        ("history", include_str!("../src/storage/history.rs")),
        ("sessions", include_str!("../src/storage/sessions.rs")),
        ("documents", include_str!("../src/storage/documents.rs")),
        ("cache", include_str!("../src/storage/cache.rs")),
        ("derived", include_str!("../src/storage/derived.rs")),
    ];
    for (name, source) in sources {
        for dependency in [
            "domain::",
            "components::",
            "world::",
            "drama::",
            "balance::",
            "background::",
            "domain::scene::",
            "orchestrator::",
        ] {
            assert!(
                !source.contains(dependency),
                "{name} depends on business module {dependency}"
            );
        }
    }
}

#[test]
fn durable_backend_records_do_not_depend_on_inference_execution() {
    for source in [
        include_str!("../src/storage/backend.rs"),
        include_str!("../src/contracts/backend.rs"),
    ] {
        assert!(!source.contains("crate::inference"));
    }
}
