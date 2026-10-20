//! Dependency checks keep new workflow/business features out of infrastructure implementations.
#[test]
fn infrastructure_has_no_gameplay_or_role_adapter_dependencies() {
    let sources = [
        ("llm", include_str!("../src/llm.rs")),
        ("inference", include_str!("../src/inference.rs")),
        ("cli", include_str!("../src/cli_transport.rs")),
        ("claude", include_str!("../src/claude_code.rs")),
        ("antigravity", include_str!("../src/antigravity.rs")),
        ("codex", include_str!("../src/codex_app_server.rs")),
        ("http", include_str!("../src/model_client.rs")),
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
            "runtime_types::",
            "role_client::",
            "world::",
            "drama::",
            "balance::",
            "background::",
            "scene_file::",
            "orchestrator::",
        ] {
            assert!(
                !source.contains(dependency),
                "{name} depends on business module {dependency}"
            );
        }
    }
}
