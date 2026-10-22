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
            "components::",
            "world::",
            "drama::",
            "expression_frequency::",
            "background::",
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

fn rust_sources(directory: &std::path::Path) -> Vec<(std::path::PathBuf, String)> {
    let mut sources = Vec::new();
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources.extend(rust_sources(&path));
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let source = std::fs::read_to_string(&path).unwrap();
            sources.push((path, source));
        }
    }
    sources
}

#[test]
fn workflow_and_consumers_use_planning_contracts_without_world_representation() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for directory in [
        "src/orchestrator",
        "src/components/review",
        "src/components/writing",
        "src/components/turns",
    ] {
        for (path, source) in rust_sources(&root.join(directory)) {
            for internal in [
                "planning::state",
                "planning::drama",
                "PlanningState",
                "DramaState",
                "InterventionAssessment",
                ".through_time",
            ] {
                assert!(
                    !source.contains(internal),
                    "{} uses Planning internals: {internal}",
                    path.display()
                );
            }
            if directory == "src/orchestrator" {
                assert!(
                    !source.contains(".state()"),
                    "{} inspects a component state",
                    path.display()
                );
            }
        }
    }
    assert!(
        !root.join("src/domain").exists(),
        "business models belong to their components"
    );
}
