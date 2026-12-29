//! Deterministic offline validation of maintained repository artifacts.

#[path = "support/runtime.rs"]
mod runtime_support;
use runtime_support::RuntimeFixture;

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use nekos::{
    components::{
        planning::{characterization::Candidate, relationship::Group},
        review::{
            AuditId,
            client::AuditTask,
            config::{AuditWorldMode, HistoryPolicy, PrefixScope},
        },
        scenes::SceneFile,
    },
    config::files as config_files,
};

fn repo_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn sorted_files_with_extension(directory: &Path, extension: &str) -> Vec<PathBuf> {
    let mut files = Vec::new();
    collect_files_with_extension(directory, extension, &mut files);
    files.sort();
    files
}

fn collect_files_with_extension(directory: &Path, extension: &str, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", directory.display()));
    for entry in entries {
        let path = entry
            .unwrap_or_else(|error| {
                panic!("failed to read entry in {}: {error}", directory.display())
            })
            .path();
        if path.is_dir() {
            collect_files_with_extension(&path, extension, out);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some(extension) {
            out.push(path);
        }
    }
}

fn is_canonical_candidate_id(id: &str) -> bool {
    let Some((pair, slug)) = id.split_once(':') else {
        return false;
    };
    if slug.is_empty() || slug.contains(':') {
        return false;
    }
    let Some((actor, counterpart)) = pair.split_once('_') else {
        return false;
    };
    if actor.is_empty() || counterpart.is_empty() || counterpart.contains('_') {
        return false;
    }
    actor.bytes().all(|byte| byte.is_ascii_lowercase())
        && counterpart.bytes().all(|byte| byte.is_ascii_lowercase())
        && slug
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

fn blank_fenced_code_blocks(markdown: &str) -> String {
    let mut output = String::with_capacity(markdown.len());
    let mut active_fence: Option<(u8, usize)> = None;
    for chunk in markdown.split_inclusive('\n') {
        let has_newline = chunk.ends_with('\n');
        let line = chunk.strip_suffix('\n').unwrap_or(chunk);
        let trimmed = line.trim_start_matches([' ', '\t']);
        let fence_byte = trimmed
            .as_bytes()
            .first()
            .copied()
            .filter(|&b| b == b'`' || b == b'~');
        if let Some(ch) = fence_byte {
            let count = trimmed.bytes().take_while(|&b| b == ch).count();
            if count >= 3 {
                match active_fence {
                    None if !(ch == b'`' && trimmed[count..].contains('`')) => {
                        active_fence = Some((ch, count));
                        if has_newline {
                            output.push('\n');
                        }
                        continue;
                    }
                    Some((open_ch, open_count))
                        if open_ch == ch
                            && count >= open_count
                            && trimmed[count..].trim().is_empty() =>
                    {
                        active_fence = None;
                        if has_newline {
                            output.push('\n');
                        }
                        continue;
                    }
                    _ => {}
                }
            }
        }
        if active_fence.is_none() {
            output.push_str(line);
        }
        if has_newline {
            output.push('\n');
        }
    }
    output
}

fn neutralize_inline_code_spans(markdown: &str) -> String {
    let bytes = markdown.as_bytes();
    let mut output = String::with_capacity(markdown.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'`' {
            let ticks = bytes[index..].iter().take_while(|&&b| b == b'`').count();
            let content_start = index + ticks;
            let mut cursor = content_start;
            let mut matched_end = None;
            while cursor < bytes.len() {
                if bytes[cursor] == b'\n' && cursor + 1 < bytes.len() && bytes[cursor + 1] == b'\n'
                {
                    break;
                }
                if bytes[cursor] == b'`' {
                    let close_ticks = bytes[cursor..].iter().take_while(|&&b| b == b'`').count();
                    if close_ticks == ticks {
                        matched_end = Some(cursor + close_ticks);
                        break;
                    }
                    cursor += close_ticks;
                } else {
                    let ch = markdown[cursor..].chars().next().unwrap();
                    cursor += ch.len_utf8();
                }
            }
            if let Some(end) = matched_end {
                output.push_str("code");
                for &byte in &bytes[content_start..end - ticks] {
                    if byte == b'\n' {
                        output.push('\n');
                    }
                }
                index = end;
                continue;
            }
            for _ in 0..ticks {
                output.push('`');
            }
            index += ticks;
            continue;
        }
        let ch = markdown[index..].chars().next().unwrap();
        output.push(ch);
        index += ch.len_utf8();
    }
    output
}

fn scan_inline_link_target(cleaned: &str, open_paren: usize) -> Option<(String, usize)> {
    let bytes = cleaned.as_bytes();
    let mut cursor = open_paren + 1;
    while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
        cursor += 1;
    }
    if cursor >= bytes.len() || bytes[cursor] == b'\n' {
        return None;
    }
    if bytes[cursor] == b')' {
        return Some((String::new(), cursor + 1));
    }

    let dest_start = cursor;
    let dest_end = if bytes[cursor] == b'<' {
        cursor += 1;
        while cursor < bytes.len() && bytes[cursor] != b'\n' && bytes[cursor] != b'>' {
            if bytes[cursor] == b'\\' {
                cursor = (cursor + 2).min(bytes.len());
            } else {
                cursor += 1;
            }
        }
        if bytes.get(cursor).copied() != Some(b'>') {
            return None;
        }
        cursor += 1;
        cursor
    } else {
        let mut paren_depth = 0usize;
        while cursor < bytes.len() {
            match bytes[cursor] {
                b'\\' => cursor = (cursor + 2).min(bytes.len()),
                b'\n' | b' ' | b'\t' => break,
                b'(' => {
                    paren_depth += 1;
                    cursor += 1;
                }
                b')' if paren_depth == 0 => break,
                b')' => {
                    paren_depth -= 1;
                    cursor += 1;
                }
                _ => {
                    let ch = cleaned[cursor..].chars().next().unwrap();
                    cursor += ch.len_utf8();
                }
            }
        }
        cursor
    };

    let destination = cleaned[dest_start..dest_end].to_owned();
    while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
        cursor += 1;
    }
    if bytes.get(cursor).copied() == Some(b')') {
        return Some((destination, cursor + 1));
    }
    if let Some(&quote) = bytes.get(cursor).filter(|&&b| matches!(b, b'"' | b'\'')) {
        cursor += 1;
        while cursor < bytes.len() && bytes[cursor] != b'\n' {
            if bytes[cursor] == b'\\' {
                cursor = (cursor + 2).min(bytes.len());
            } else if bytes[cursor] == quote {
                cursor += 1;
                break;
            } else {
                cursor += 1;
            }
        }
        while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
            cursor += 1;
        }
        if bytes.get(cursor).copied() == Some(b')') {
            return Some((destination, cursor + 1));
        }
    }
    None
}

fn extract_reference_link_definitions(cleaned: &str) -> Vec<(usize, String)> {
    let mut defs = Vec::new();
    for (idx, raw_line) in cleaned.lines().enumerate() {
        let line_no = idx + 1;
        let leading_spaces = raw_line.bytes().take_while(|&b| b == b' ').count();
        if leading_spaces > 3 {
            continue;
        }
        let rest = &raw_line[leading_spaces..];
        let Some(after_open) = rest.strip_prefix('[') else {
            continue;
        };
        if after_open.starts_with('^') {
            continue;
        }
        let mut cursor = 0usize;
        let after_bytes = after_open.as_bytes();
        let mut closed = None;
        while cursor < after_bytes.len() {
            if after_bytes[cursor] == b'\\' {
                cursor = (cursor + 2).min(after_bytes.len());
                continue;
            }
            if after_bytes[cursor] == b'[' {
                break;
            }
            if after_bytes[cursor] == b']' {
                closed = Some(cursor);
                break;
            }
            cursor += 1;
        }
        let Some(label_end) = closed else {
            continue;
        };
        if after_open[..label_end].trim().is_empty() {
            continue;
        }
        let Some(after_colon) = after_open[label_end + 1..].strip_prefix(':') else {
            continue;
        };
        let target = after_colon.trim();
        if !target.is_empty() {
            defs.push((line_no, target.to_owned()));
        }
    }
    defs
}

fn extract_markdown_links(markdown: &str) -> Vec<(usize, String)> {
    let cleaned = neutralize_inline_code_spans(&blank_fenced_code_blocks(markdown));
    let bytes = cleaned.as_bytes();
    let mut links = Vec::new();
    let mut index = 0;
    let mut line_number = 1usize;
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            let next = (index + 2).min(bytes.len());
            line_number += cleaned[index..next].matches('\n').count();
            index = next;
            continue;
        }
        if bytes[index] == b'[' {
            let open_line = line_number;
            let mut bracket_depth = 1usize;
            let mut cursor = index + 1;
            while cursor < bytes.len() && bracket_depth > 0 {
                if bytes[cursor] == b'\\' {
                    cursor = (cursor + 2).min(bytes.len());
                    continue;
                }
                if bytes[cursor] == b'\n' && cursor + 1 < bytes.len() && bytes[cursor + 1] == b'\n'
                {
                    break;
                }
                if bytes[cursor] == b'[' {
                    bracket_depth += 1;
                } else if bytes[cursor] == b']' {
                    bracket_depth -= 1;
                }
                let ch = cleaned[cursor..].chars().next().unwrap();
                cursor += ch.len_utf8();
            }
            if bracket_depth == 0
                && cursor < bytes.len()
                && bytes[cursor] == b'('
                && let Some((raw_target, next)) = scan_inline_link_target(&cleaned, cursor)
            {
                links.push((open_line, raw_target));
                line_number += cleaned[index..next].matches('\n').count();
                index = next;
                continue;
            }
        }
        if bytes[index] == b'\n' {
            line_number += 1;
        }
        let ch = cleaned[index..].chars().next().unwrap();
        index += ch.len_utf8();
    }
    links.extend(extract_reference_link_definitions(&cleaned));
    links
}

fn normalize_relative_markdown_target(raw_target: &str) -> Option<&str> {
    let trimmed = raw_target.trim();
    if trimmed.is_empty() {
        return Some("");
    }
    let destination = if let Some(rest) = trimmed.strip_prefix('<') {
        rest.split_once('>').map_or(rest, |(inside, _)| inside)
    } else {
        trimmed.split_whitespace().next().unwrap_or("")
    };
    for prefix in [
        "http://",
        "https://",
        "mailto:",
        "file://",
        "conversation://",
        "#",
    ] {
        if destination.starts_with(prefix) {
            return None;
        }
    }
    let path_part = destination
        .split_once('#')
        .map_or(destination, |(path, _)| path);
    Some(path_part)
}

#[test]
fn tracked_configs_and_scenes_load_and_validate() {
    let root = repo_root();
    let runtime_path = root.join("runtime.toml");
    let raw_runtime = config_files::read_path(&runtime_path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", runtime_path.display()));
    let runtime_fixture = RuntimeFixture::new();
    let runtime_file = runtime_fixture
        .parse(&raw_runtime)
        .unwrap_or_else(|error| panic!("failed to parse {}: {error:?}", runtime_path.display()));
    let checked = runtime_file
        .resolve(&runtime_path)
        .unwrap_or_else(|error| panic!("failed to validate {}: {error:?}", runtime_path.display()));
    assert!(
        checked.planner().is_some(),
        "tracked runtime.toml + planning.toml should enable planner"
    );
    assert!(
        checked.drama_designer().is_some(),
        "tracked runtime.toml + planning.toml should enable drama_designer"
    );
    let review = checked.review();
    let continuity = review.continuity();
    assert_eq!(continuity.id.as_str(), "continuity_reality");
    let provenance = review
        .audit(&AuditId::new("provenance_authority").unwrap())
        .expect("shipped provenance review must run independently");
    let interaction = review
        .audit(&AuditId::new("interaction_continuity").unwrap())
        .expect("shipped interaction continuity review must exist");
    assert_eq!(provenance.task, AuditTask::General);
    assert_eq!(interaction.task, AuditTask::General);
    assert_ne!(provenance.task_instructions, continuity.task_instructions);
    assert_ne!(interaction.task_instructions, continuity.task_instructions);
    assert_ne!(interaction.task_instructions, provenance.task_instructions);
    let expected_scope = PrefixScope::Shared("review_full".into());
    assert_eq!(review.verification.prefix_scope, expected_scope);
    assert_eq!(review.revision_continuity.prefix_scope, expected_scope);
    assert_eq!(
        review.revision_continuity.instructions,
        review.verification.instructions
    );
    for audit in [continuity, provenance, interaction] {
        assert_eq!(audit.world, AuditWorldMode::Review);
        assert_eq!(audit.history, HistoryPolicy::full());
        assert_eq!(audit.prefix_scope, expected_scope);
        assert_eq!(audit.instructions, review.verification.instructions);
    }

    let mut enabled: toml::Value = toml::from_str(&raw_runtime).unwrap();
    assert!(enabled["adv"]["enabled"].is_bool());
    assert!(enabled["adv"]["images"]["enabled"].is_bool());
    enabled["adv"]["enabled"] = true.into();
    for images in [false, true] {
        enabled["adv"]["images"]["enabled"] = images.into();
        let config = runtime_fixture
            .parse(&toml::to_string(&enabled).unwrap())
            .unwrap()
            .resolve(&runtime_path)
            .unwrap();
        assert_eq!(config.adv().as_ref().unwrap().painting().is_some(), images);
    }

    let scenes_dir = root.join("content/nekopara/scenes");
    let mut scene_files = Vec::new();
    for entry in std::fs::read_dir(&scenes_dir)
        .unwrap()
        .chain(std::fs::read_dir(root.join("content/nekopara/eval/scenes")).unwrap())
    {
        let path = entry.unwrap().path();
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if file_name == "README.md" {
            continue;
        }
        assert_eq!(
            path.extension().and_then(|ext| ext.to_str()),
            Some("toml"),
            "unexpected non-scene file in scenes/: {}",
            path.display()
        );
        scene_files.push(path);
    }
    scene_files.sort();
    assert!(!scene_files.is_empty(), "expected tracked scenes/*.toml");

    let mut scene_ids = BTreeSet::new();
    for path in scene_files {
        let scene = SceneFile::load(&path)
            .unwrap_or_else(|error| panic!("invalid scene {}: {error}", path.display()));
        assert!(
            scene_ids.insert(scene.id().to_owned()),
            "duplicate scene id {:?} in {}",
            scene.id(),
            path.display()
        );
    }
}

#[test]
fn production_targets_preserve_specific_relationships_and_reach_characterizations() {
    use nekos::components::planning::drama::{
        Candidate as DramaCandidate, Eligibility,
        realization::{Target, sample},
    };
    let environment = RuntimeFixture::new();
    let runtime = environment.load(&repo_root().join("runtime.toml")).unwrap();
    let catalog = runtime.drama_designer().expect("shipped drama catalog");
    for (id, target) in [
        ("maple_3", Target::Player),
        ("maple_6", Target::Player),
        ("shigure_3", Target::SceneNpc),
        ("vanilla_3", Target::Specific("巧克力".into())),
        ("chocola_5", Target::Specific("香草".into())),
        ("coconut_5", Target::Specific("红豆".into())),
        ("cinnamon_4", Target::Specific("枫".into())),
    ] {
        let f = catalog.facets().iter().find(|f| f.id == id).unwrap();
        assert!(f.profiles.iter().all(|p| p.target == target), "{id}");
    }
    let pool: Vec<_> = catalog
        .characters()
        .iter()
        .map(|actor| {
            DramaCandidate::from_projection(&Eligibility {
                actor: actor.clone(),
                available: true,
                exclusions: vec![],
                active_facets: vec![],
                present: false,
            })
        })
        .collect();
    for candidate in &catalog.characterizations().candidates {
        let f = catalog
            .facets()
            .iter()
            .find(|f| f.id == candidate.facet_id)
            .unwrap();
        assert!(
            (0..256).any(|n| {
                sample(
                    catalog.counterpart_selection(),
                    f,
                    &candidate.actor,
                    &pool,
                    runtime.player_character(),
                    &n.to_string(),
                )
                .counterpart()
                .map(String::as_str)
                    == Some(candidate.counterpart.as_str())
            }),
            "unreachable characterization: {}",
            candidate.id
        );
    }
}

fn load_evidence_candidate_ids(evidence_path: &Path) -> BTreeSet<String> {
    let evidence: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(evidence_path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", evidence_path.display())),
    )
    .unwrap_or_else(|e| panic!("failed to parse {}: {e}", evidence_path.display()));
    let evidence_candidates = evidence
        .get("candidates")
        .and_then(serde_json::Value::as_array)
        .unwrap_or_else(|| {
            panic!(
                "{} must contain a `candidates` array",
                evidence_path.display()
            )
        });

    let mut evidence_ids = BTreeSet::new();
    for entry in evidence_candidates {
        let id = entry
            .get("id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_else(|| {
                panic!(
                    "every entry in {}.candidates must have a string `id`",
                    evidence_path.display()
                )
            });
        assert!(
            is_canonical_candidate_id(id),
            "non-canonical candidate id {id:?} in {}",
            evidence_path.display()
        );
        assert!(
            evidence_ids.insert(id.to_owned()),
            "duplicate candidate id {id:?} in {}",
            evidence_path.display()
        );
    }
    evidence_ids
}

#[test]
fn characterization_catalogs_and_evidence_keep_canonical_ids() {
    let root = repo_root();
    let candidates_path = root.join("content/nekopara/catalogs/drama-characterizations.json");
    let groups_path = root.join("content/nekopara/catalogs/relationship-groups.json");
    let evidence_path = root.join("docs/reference/characterization-evidence.json");

    let candidates: Vec<Candidate> = serde_json::from_str(
        &std::fs::read_to_string(&candidates_path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", candidates_path.display())),
    )
    .unwrap_or_else(|e| panic!("failed to parse {}: {e}", candidates_path.display()));
    assert!(
        !candidates.is_empty(),
        "{} must not be empty",
        candidates_path.display()
    );

    let mut catalog_by_id = std::collections::BTreeMap::new();
    for candidate in &candidates {
        assert!(
            is_canonical_candidate_id(&candidate.id),
            "non-canonical candidate id {:?} in {} (expected <actor>_<counterpart>:<slug>)",
            candidate.id,
            candidates_path.display()
        );
        assert!(
            catalog_by_id
                .insert(candidate.id.clone(), candidate)
                .is_none(),
            "duplicate candidate id {:?} in {}",
            candidate.id,
            candidates_path.display()
        );
    }

    let groups: Vec<Group> = serde_json::from_str(
        &std::fs::read_to_string(&groups_path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", groups_path.display())),
    )
    .unwrap_or_else(|e| panic!("failed to parse {}: {e}", groups_path.display()));
    assert!(
        !groups.is_empty(),
        "{} must not be empty",
        groups_path.display()
    );

    let mut group_ids = BTreeSet::new();
    for group in &groups {
        assert!(
            group_ids.insert(group.id.clone()),
            "duplicate relationship group id {:?} in {}",
            group.id,
            groups_path.display()
        );
        assert!(
            !group.candidate_ids.is_empty(),
            "relationship group {:?} has empty candidate_ids",
            group.id
        );
        let mut seen_in_group = BTreeSet::new();
        for candidate_id in &group.candidate_ids {
            assert!(
                seen_in_group.insert(candidate_id.as_str()),
                "duplicate candidate_id {:?} in relationship group {:?}",
                candidate_id,
                group.id
            );
            let candidate = catalog_by_id.get(candidate_id).unwrap_or_else(|| {
                panic!(
                    "relationship group {:?} references unknown candidate_id {:?}",
                    group.id, candidate_id
                )
            });
            assert!(
                candidate.actor == group.actor && candidate.counterpart == group.counterpart,
                "relationship group {:?} ({} -> {}) references candidate {:?} with mismatched pair ({} -> {})",
                group.id,
                group.actor,
                group.counterpart,
                candidate_id,
                candidate.actor,
                candidate.counterpart
            );
        }
    }

    let catalog_ids: BTreeSet<String> = catalog_by_id.into_keys().collect();
    let evidence_ids = load_evidence_candidate_ids(&evidence_path);
    let missing_in_evidence: Vec<_> = catalog_ids.difference(&evidence_ids).collect();
    let extra_in_evidence: Vec<_> = evidence_ids.difference(&catalog_ids).collect();
    assert!(
        missing_in_evidence.is_empty() && extra_in_evidence.is_empty(),
        "characterization catalog and evidence ID sets diverged: missing_in_evidence={missing_in_evidence:?}, extra_in_evidence={extra_in_evidence:?}"
    );
}

#[test]
fn characterization_evidence_store_and_markdown_citations_pass() {
    let root = repo_root();
    let evidence_path = root.join("docs/reference/characterization-evidence.json");
    let transcripts_dir = root.join("raw_transcripts");
    let documents: Vec<_> = nekos_tools::evidence::EVIDENCE_MARKDOWN_PATHS
        .iter()
        .map(|path| root.join(path))
        .collect();
    let report = nekos_tools::evidence::check_evidence_with_catalogs(
        &evidence_path,
        &documents.iter().map(PathBuf::as_path).collect::<Vec<_>>(),
        transcripts_dir.is_dir().then_some(&transcripts_dir),
        nekos_tools::evidence::CatalogPaths {
            facets_path: Some(&root.join("content/nekopara/catalogs/drama-facets.json")),
            characterizations_path: Some(
                &root.join("content/nekopara/catalogs/drama-characterizations.json"),
            ),
            groups_path: Some(&root.join("content/nekopara/catalogs/relationship-groups.json")),
        },
    )
    .unwrap_or_else(|e| panic!("failed to run evidence check: {e}"));
    assert!(report.errors.is_empty(), "{}", report.errors.join("\n"));
}

#[test]
fn maintained_markdown_relative_links_resolve() {
    let root = repo_root();
    let canon_root = root
        .canonicalize()
        .unwrap_or_else(|error| panic!("failed to canonicalize {}: {error}", root.display()));
    let mut markdown_files = vec![
        root.join("README.md"),
        root.join("AGENTS.md"),
        root.join("tools/README.md"),
        root.join("tools/probes/README.md"),
        root.join("tools/character/README.md"),
        root.join("tools/character/DECISIONS.md"),
        root.join("tools/character/specs/prepare-commission.md"),
        root.join("src/cli/repl/web/frontend/adv/README.md"),
        root.join("storage-migrate/README.md"),
        root.join("content/nekopara/scenes/README.md"),
        root.join("content/nekopara/README.md"),
        root.join("content/nekopara/LICENSE.md"),
        root.join("content/nekopara/assets/characters/README.md"),
    ];
    let docs_markdown = sorted_files_with_extension(&root.join("docs"), "md");
    assert!(!docs_markdown.is_empty(), "expected docs/**/*.md files");
    markdown_files.extend(docs_markdown);

    for md_path in markdown_files {
        let content = std::fs::read_to_string(&md_path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", md_path.display()));
        let parent = md_path.parent().unwrap_or(root);
        for (line, raw_target) in extract_markdown_links(&content) {
            let Some(path_part) = normalize_relative_markdown_target(&raw_target) else {
                continue;
            };
            assert!(
                !path_part.is_empty(),
                "{}:{line}: empty Markdown link target ({raw_target:?})",
                md_path.display()
            );
            assert!(
                !Path::new(path_part).is_absolute(),
                "{}:{line}: maintained Markdown must use repository-relative paths, not absolute path {raw_target:?}",
                md_path.display()
            );
            let resolved = parent.join(path_part);
            assert!(
                resolved.exists(),
                "{}:{line}: broken relative Markdown link {:?} (resolved to {})",
                md_path.display(),
                raw_target,
                resolved.display()
            );
            let canon_target = resolved.canonicalize().unwrap_or_else(|error| {
                panic!(
                    "{}:{line}: failed to canonicalize {}: {error}",
                    md_path.display(),
                    resolved.display()
                )
            });
            let rel_target = canon_target.strip_prefix(&canon_root).unwrap_or_else(|_| {
                panic!(
                    "{}:{line}: Markdown link {raw_target:?} escapes repository root ({})",
                    md_path.display(),
                    canon_target.display()
                )
            });
            for forbidden_top in ["worklog", "target", ".git"] {
                assert!(
                    !rel_target.starts_with(forbidden_top),
                    "{}:{line}: maintained Markdown must stand on its own without linking into `{forbidden_top}/` ({raw_target:?})",
                    md_path.display()
                );
            }
        }
    }
}

fn path_relative_posix(path: &Path, base: &Path) -> Option<String> {
    let rel = path.strip_prefix(base).ok()?;
    let parts: Vec<String> = rel
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect();
    Some(parts.join("/"))
}

fn find_docs_index_and_layout_violations(
    docs_rel_paths: &[String],
    indexed_docs_rel_paths: &BTreeSet<String>,
) -> Vec<String> {
    const ALLOWED_DEV_SUBDIRS: &[&str] = &["architecture", "behavior", "content", "decisions"];

    let mut violations = Vec::new();
    for rel in docs_rel_paths {
        if rel == "README.md" {
            continue;
        }
        let segments: Vec<&str> = rel.split('/').collect();
        let valid_layout = match segments.as_slice() {
            ["user" | "dev", _] => true,
            ["dev", subdir, _] => ALLOWED_DEV_SUBDIRS.contains(subdir),
            _ => false,
        };
        if !valid_layout {
            violations.push(format!(
                "docs/{rel}: unexpected docs layout (allowed: docs/user/*.md, docs/dev/*.md, or docs/dev/{{{}}}/*.md; standalone tool docs belong under their own tool directory)",
                ALLOWED_DEV_SUBDIRS.join(",")
            ));
        }
        if !indexed_docs_rel_paths.contains(rel) {
            violations.push(format!(
                "docs/{rel}: not linked from docs/README.md (every maintained docs Markdown file must be indexed in docs/README.md)"
            ));
        }
    }
    violations
}

#[test]
fn docs_layout_and_readme_index_stay_complete() {
    let root = repo_root();
    let docs_dir = root
        .join("docs")
        .canonicalize()
        .unwrap_or_else(|error| panic!("failed to canonicalize docs/: {error}"));
    let docs_markdown = sorted_files_with_extension(&docs_dir, "md");
    assert!(!docs_markdown.is_empty(), "expected docs/**/*.md files");

    let docs_rel_paths: Vec<String> = docs_markdown
        .iter()
        .map(|path| {
            let canon = path.canonicalize().unwrap_or_else(|error| {
                panic!("failed to canonicalize {}: {error}", path.display())
            });
            path_relative_posix(&canon, &docs_dir).unwrap_or_else(|| {
                panic!("expected {} to be inside docs/", canon.display())
            })
        })
        .collect();

    let readme_path = docs_dir.join("README.md");
    let readme_content = std::fs::read_to_string(&readme_path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", readme_path.display()));
    let mut indexed_docs_rel_paths = BTreeSet::new();
    for (_, raw_target) in extract_markdown_links(&readme_content) {
        let Some(path_part) = normalize_relative_markdown_target(&raw_target) else {
            continue;
        };
        if path_part.is_empty() {
            continue;
        }
        let resolved = docs_dir.join(path_part);
        if let Ok(canon_target) = resolved.canonicalize()
            && let Some(rel) = path_relative_posix(&canon_target, &docs_dir)
        {
            indexed_docs_rel_paths.insert(rel);
        }
    }

    let violations =
        find_docs_index_and_layout_violations(&docs_rel_paths, &indexed_docs_rel_paths);
    assert!(
        violations.is_empty(),
        "docs layout / docs/README.md index violations:\n{}",
        violations.join("\n")
    );
}

/// Match the exact file set packaged by `scripts/package-linux-gnu.sh`.
fn is_bundled_release_path(rel_target: &Path) -> bool {
    const BUNDLED_FILES: &[&str] = &[
        "runtime.toml",
        "content/nekopara/pack.toml",
        "content/nekopara/README.md",
        "content/nekopara/NOTICE.md",
        "content/nekopara/LICENSE.md",
        "content/nekopara/planning.toml",
        "content/nekopara/writing.toml",
        "content/nekopara/review.toml",
        "content/nekopara/options.toml",
        "LICENSE",
        "content/nekopara/scenes/README.md",
    ];
    if BUNDLED_FILES
        .iter()
        .any(|allowed| rel_target == Path::new(allowed))
    {
        return true;
    }
    if ["guides", "cast", "catalogs", "prompts"]
        .iter()
        .any(|sub| rel_target.starts_with(Path::new("content/nekopara").join(sub)))
    {
        return true;
    }
    if rel_target.parent() == Some(Path::new("content/nekopara/assets/characters/v1")) {
        let name = rel_target.file_name().and_then(|s| s.to_str());
        let manifest: serde_json::Value = serde_json::from_str(include_str!(
            "../content/nekopara/assets/characters/v1/manifest.json"
        ))
        .unwrap();
        return name == Some("manifest.json")
            || name.and_then(|s| s.strip_suffix(".png")).is_some_and(|id| {
                manifest["actors"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|a| a["id"] == id)
            });
    }
    if rel_target.starts_with("docs/user") || rel_target.starts_with("prompts") {
        return true;
    }
    if rel_target.parent() == Some(Path::new("content/nekopara/scenes"))
        && rel_target.extension().and_then(|ext| ext.to_str()) == Some("toml")
        && let Some(name) = rel_target.file_name().and_then(|name| name.to_str())
    {
        return name.starts_with("la-soleil-");
    }
    false
}

#[test]
fn user_docs_and_dist_readme_stay_self_contained() {
    let root = repo_root();
    let canon_root = root
        .canonicalize()
        .unwrap_or_else(|error| panic!("failed to canonicalize {}: {error}", root.display()));
    let mut bundled_markdown = sorted_files_with_extension(&root.join("docs/user"), "md");
    assert!(
        !bundled_markdown.is_empty(),
        "expected docs/user/**/*.md files"
    );
    bundled_markdown.push(root.join("content/nekopara/scenes/README.md"));
    bundled_markdown.push(root.join("content/nekopara/README.md"));
    bundled_markdown.push(root.join("content/nekopara/LICENSE.md"));

    for md_path in bundled_markdown {
        let content = std::fs::read_to_string(&md_path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", md_path.display()));
        let parent = md_path.parent().unwrap_or(root);
        for (line, raw_target) in extract_markdown_links(&content) {
            let Some(path_part) = normalize_relative_markdown_target(&raw_target) else {
                continue;
            };
            let canon_target = parent.join(path_part).canonicalize().unwrap_or_else(|error| {
                panic!(
                    "{}:{line}: failed to resolve {raw_target:?}: {error}",
                    md_path.display()
                )
            });
            let rel_target = canon_target.strip_prefix(&canon_root).unwrap();
            assert!(
                is_bundled_release_path(rel_target),
                "{}:{line}: bundled user documentation must only link to release-packaged files (unexpected link to {})",
                md_path.display(),
                rel_target.display()
            );
        }
    }

    // Release archive README.md is composed from README.md up to the dist marker plus
    // scripts/templates/README.dist-appendix.md (see scripts/package-linux-gnu.sh).
    const DIST_README_MARKER: &str = "<!-- nekos:dist-readme-end -->";
    let root_readme = root.join("README.md");
    let root_readme_content = std::fs::read_to_string(&root_readme)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", root_readme.display()));
    let marker_lines: Vec<usize> = root_readme_content
        .lines()
        .enumerate()
        .filter_map(|(idx, line)| (line == DIST_README_MARKER).then_some(idx))
        .collect();
    assert_eq!(
        marker_lines.len(),
        1,
        "{}: expected exactly one `{DIST_README_MARKER}` marker line",
        root_readme.display()
    );
    let root_readme_prefix = root_readme_content
        .lines()
        .take(marker_lines[0])
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !root_readme_prefix.trim().is_empty(),
        "{}: release README prefix before `{DIST_README_MARKER}` must not be empty",
        root_readme.display()
    );

    let dist_appendix = root.join("scripts/templates/README.dist-appendix.md");
    let dist_appendix_content = std::fs::read_to_string(&dist_appendix)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", dist_appendix.display()));
    assert!(
        !dist_appendix_content.trim().is_empty(),
        "{}: dist README appendix must not be empty",
        dist_appendix.display()
    );

    for (source_path, content) in [
        (&root_readme, root_readme_prefix.as_str()),
        (&dist_appendix, dist_appendix_content.as_str()),
    ] {
        for (line, raw_target) in extract_markdown_links(content) {
            let Some(path_part) = normalize_relative_markdown_target(&raw_target) else {
                continue;
            };
            let canon_target = root.join(path_part).canonicalize().unwrap_or_else(|error| {
                panic!(
                    "{}:{line}: dist README link {raw_target:?} does not resolve from archive root: {error}",
                    source_path.display()
                )
            });
            let rel_target = canon_target.strip_prefix(&canon_root).unwrap();
            assert!(
                is_bundled_release_path(rel_target),
                "{}:{line}: dist README must only link to release-packaged files (unexpected link to {})",
                source_path.display(),
                rel_target.display()
            );
        }
    }
}

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Blank Rust comments (and optionally string/char literals) while preserving line numbers.
fn sanitize_rust_source(source: &str, blank_strings: bool, keep_doc_comments: bool) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut i = 0usize;
    let push_blank = |out: &mut String, slice: &str| {
        for ch in slice.chars() {
            if ch == '\n' {
                out.push('\n');
            } else {
                out.push(' ');
            }
        }
    };

    while i < bytes.len() {
        // Line comment (`///` optionally preserved as doc comment; `////` is a normal comment).
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            let start = i;
            let is_doc = keep_doc_comments
                && bytes.get(i + 2) == Some(&b'/')
                && bytes.get(i + 3) != Some(&b'/');
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            if is_doc {
                out.push_str(&source[start..i]);
            } else {
                push_blank(&mut out, &source[start..i]);
            }
            continue;
        }
        // Nested block comment `/* ... */`.
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let start = i;
            let mut depth = 1usize;
            i += 2;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            push_blank(&mut out, &source[start..i]);
            continue;
        }
        // Raw string literal: r"...", r#"..."#, br#"..."#, cr#"..."#.
        let raw_prefix = if bytes[i] == b'r'
            && (i == 0 || !is_ident_continue(bytes[i - 1]))
        {
            Some(i + 1)
        } else if matches!(bytes[i], b'b' | b'c')
            && bytes.get(i + 1) == Some(&b'r')
            && (i == 0 || !is_ident_continue(bytes[i - 1]))
        {
            Some(i + 2)
        } else {
            None
        };
        if let Some(mut j) = raw_prefix {
            let mut hashes = 0usize;
            while bytes.get(j) == Some(&b'#') {
                hashes += 1;
                j += 1;
            }
            if bytes.get(j) == Some(&b'"') {
                let start = i;
                j += 1;
                while j < bytes.len() {
                    if bytes[j] == b'"'
                        && j + hashes < bytes.len()
                        && bytes[j + 1..=j + hashes].iter().all(|&b| b == b'#')
                    {
                        j += 1 + hashes;
                        break;
                    }
                    j += 1;
                }
                if blank_strings {
                    push_blank(&mut out, &source[start..j]);
                } else {
                    out.push_str(&source[start..j]);
                }
                i = j;
                continue;
            }
        }
        // Normal / byte / C string literal.
        if bytes[i] == b'"' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(bytes.len());
                } else if bytes[i] == b'"' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            if blank_strings {
                push_blank(&mut out, &source[start..i]);
            } else {
                out.push_str(&source[start..i]);
            }
            continue;
        }
        // Char or byte-char literal (skip Rust lifetimes like `'a` or `'static`).
        if bytes[i] == b'\'' {
            let mut j = i + 1;
            if bytes.get(j) == Some(&b'\\') {
                j += 2;
                while j < bytes.len() && bytes[j] != b'\'' && bytes[j] != b'\n' && j - i <= 12 {
                    j += 1;
                }
                if bytes.get(j) == Some(&b'\'') {
                    j += 1;
                    if blank_strings {
                        push_blank(&mut out, &source[i..j]);
                    } else {
                        out.push_str(&source[i..j]);
                    }
                    i = j;
                    continue;
                }
            } else if j < bytes.len() && bytes[j] != b'\n' {
                let ch = source[j..].chars().next().unwrap();
                let next = j + ch.len_utf8();
                if bytes.get(next) == Some(&b'\'') {
                    let end = next + 1;
                    if blank_strings {
                        push_blank(&mut out, &source[i..end]);
                    } else {
                        out.push_str(&source[i..end]);
                    }
                    i = end;
                    continue;
                }
            }
        }
        let ch = source[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn line_number_at(source: &str, byte_offset: usize) -> usize {
    source[..byte_offset.min(source.len())]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
        + 1
}

fn skip_ws_and_doc_lines(source: &str, mut cursor: usize) -> usize {
    let bytes = source.as_bytes();
    while cursor < bytes.len() {
        if bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        } else if bytes[cursor] == b'/' && bytes.get(cursor + 1) == Some(&b'/') {
            while cursor < bytes.len() && bytes[cursor] != b'\n' {
                cursor += 1;
            }
        } else {
            break;
        }
    }
    cursor
}

fn skip_balanced(source: &str, start: usize, open: u8, close: u8) -> usize {
    let bytes = source.as_bytes();
    if bytes.get(start) != Some(&open) {
        return start;
    }
    let mut depth = 0usize;
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == open {
            depth += 1;
        } else if bytes[i] == close {
            depth -= 1;
            if depth == 0 {
                return i + 1;
            }
        }
        i += 1;
    }
    bytes.len()
}

fn skip_attributes(source: &str, mut cursor: usize) -> usize {
    let bytes = source.as_bytes();
    loop {
        cursor = skip_ws_and_doc_lines(source, cursor);
        if bytes.get(cursor) == Some(&b'#') && bytes.get(cursor + 1) == Some(&b'[') {
            cursor = skip_balanced(source, cursor + 1, b'[', b']');
        } else {
            return cursor;
        }
    }
}

fn is_cfg_test_attribute(attr: &str) -> bool {
    let compact: String = attr.chars().filter(|c| !c.is_whitespace()).collect();
    compact == "#[cfg(test)]"
        || compact.starts_with("#[cfg(all(test,")
        || compact.contains(",test)")
        || compact.contains(",test,")
}

/// Skip the item attached to an attribute (from start of item to its closing `}` or `;`).
fn find_attached_item_end(source: &str, start: usize) -> usize {
    let bytes = source.as_bytes();
    let mut i = skip_attributes(source, start);
    while i < bytes.len() {
        match bytes[i] {
            b'{' => return skip_balanced(source, i, b'{', b'}'),
            b';' => return i + 1,
            b'(' => i = skip_balanced(source, i, b'(', b')'),
            b'[' => i = skip_balanced(source, i, b'[', b']'),
            _ => i += 1,
        }
    }
    bytes.len()
}

/// Blank out all `#[cfg(test)]` items (modules, functions, impls, uses) while preserving line numbers.
fn strip_cfg_test_items(sanitized: &str) -> String {
    let bytes = sanitized.as_bytes();
    let mut out = String::with_capacity(sanitized.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'#' && bytes.get(i + 1) == Some(&b'[') {
            let attr_end = skip_balanced(sanitized, i + 1, b'[', b']');
            if is_cfg_test_attribute(&sanitized[i..attr_end]) {
                let item_end = find_attached_item_end(sanitized, attr_end);
                for ch in sanitized[i..item_end].chars() {
                    out.push(if ch == '\n' { '\n' } else { ' ' });
                }
                i = item_end;
                continue;
            }
        }
        let ch = sanitized[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn read_ident(source: &str, start: usize) -> Option<(&str, usize)> {
    let bytes = source.as_bytes();
    if !bytes.get(start).copied().is_some_and(is_ident_start) {
        return None;
    }
    let mut end = start + 1;
    while bytes.get(end).copied().is_some_and(is_ident_continue) {
        end += 1;
    }
    Some((&source[start..end], end))
}

fn find_forbidden_public_validators(source: &str) -> Vec<(usize, String)> {
    let cleaned = strip_cfg_test_items(&sanitize_rust_source(source, true, false));
    let bytes = cleaned.as_bytes();
    let mut hits = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some((ident, next)) = read_ident(&cleaned, i) {
            if ident == "pub" {
                let mut cursor = skip_ws_and_doc_lines(&cleaned, next);
                // `pub(crate)` / `pub(super)` / `pub(in ...)` are internal helpers allowed by I-2.
                if bytes.get(cursor) != Some(&b'(') {
                    while let Some((kw, after_kw)) = read_ident(&cleaned, cursor) {
                        if matches!(kw, "const" | "async" | "unsafe") {
                            cursor = skip_ws_and_doc_lines(&cleaned, after_kw);
                            continue;
                        }
                        if kw == "fn" {
                            let fn_cursor = skip_ws_and_doc_lines(&cleaned, after_kw);
                            if let Some((fn_name, _)) = read_ident(&cleaned, fn_cursor)
                                && (fn_name.starts_with("validate")
                                    || fn_name.starts_with("valid_")
                                    || fn_name == "is_valid"
                                    || fn_name.starts_with("is_valid_"))
                            {
                                hits.push((
                                    line_number_at(&cleaned, i),
                                    format!("pub fn {fn_name}"),
                                ));
                            }
                        }
                        break;
                    }
                }
            }
            i = next;
        } else {
            i += cleaned[i..].chars().next().unwrap().len_utf8();
        }
    }
    hits
}

fn find_cfg_test_pub_widenings(source: &str) -> Vec<(usize, String)> {
    let cleaned = sanitize_rust_source(source, true, false);
    let bytes = cleaned.as_bytes();
    let mut hits = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'#' && bytes.get(i + 1) == Some(&b'[') {
            let attr_end = skip_balanced(&cleaned, i + 1, b'[', b']');
            if is_cfg_test_attribute(&cleaned[i..attr_end]) {
                let item_start = skip_attributes(&cleaned, attr_end);
                if let Some(("pub", after_pub)) = read_ident(&cleaned, item_start) {
                    let line = line_number_at(&cleaned, i);
                    let snippet = cleaned[item_start..]
                        .lines()
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_owned();
                    let _ = after_pub;
                    hits.push((line, snippet));
                }
                i = attr_end;
                continue;
            }
        }
        i += cleaned[i..].chars().next().unwrap().len_utf8();
    }
    hits
}

fn find_ident_occurrences(source: &str, targets: &[&str]) -> Vec<(usize, String)> {
    let cleaned = strip_cfg_test_items(&sanitize_rust_source(source, true, false));
    let bytes = cleaned.as_bytes();
    let mut hits = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some((ident, next)) = read_ident(&cleaned, i) {
            if targets.contains(&ident) {
                hits.push((line_number_at(&cleaned, i), ident.to_owned()));
            }
            i = next;
        } else {
            i += cleaned[i..].chars().next().unwrap().len_utf8();
        }
    }
    hits
}

fn find_config_default_violations(source: &str) -> Vec<(usize, String)> {
    let cleaned = strip_cfg_test_items(&sanitize_rust_source(source, true, false));
    let bytes = cleaned.as_bytes();
    let mut hits = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'#' && bytes.get(i + 1) == Some(&b'[') {
            let group_start = i;
            let mut cursor = i;
            let mut has_derive_default = false;
            let mut has_derive_deserialize = false;
            while bytes.get(cursor) == Some(&b'#') && bytes.get(cursor + 1) == Some(&b'[') {
                let attr_end = skip_balanced(&cleaned, cursor + 1, b'[', b']');
                let attr = &cleaned[cursor..attr_end];
                let compact: String = attr.chars().filter(|c| !c.is_whitespace()).collect();
                if compact.starts_with("#[serde(")
                    && (compact.contains("(default)")
                        || compact.contains("(default,")
                        || compact.contains(",default)")
                        || compact.contains(",default,")
                        || compact.contains("default="))
                {
                    hits.push((line_number_at(&cleaned, cursor), attr.trim().to_owned()));
                }
                if compact.starts_with("#[derive(") {
                    let inner = &attr[attr.find('(').unwrap() + 1..attr.rfind(')').unwrap()];
                    let derived: Vec<&str> = inner.split(',').map(str::trim).collect();
                    if derived.iter().any(|d| *d == "Default" || d.ends_with("::Default")) {
                        has_derive_default = true;
                    }
                    if derived
                        .iter()
                        .any(|d| *d == "Deserialize" || d.ends_with("::Deserialize"))
                    {
                        has_derive_deserialize = true;
                    }
                }
                cursor = skip_ws_and_doc_lines(&cleaned, attr_end);
            }
            if has_derive_default {
                let is_pub = read_ident(&cleaned, cursor)
                    .is_some_and(|(kw, after)| kw == "pub" && bytes.get(after) != Some(&b'('));
                if is_pub || has_derive_deserialize {
                    hits.push((
                        line_number_at(&cleaned, group_start),
                        "#[derive(Default)] on config/deserialized type".into(),
                    ));
                }
            }
            i = cursor.max(group_start + 1);
            continue;
        }
        if let Some(("impl", next)) = read_ident(&cleaned, i) {
            let mut cursor = skip_ws_and_doc_lines(&cleaned, next);
            if bytes.get(cursor) == Some(&b'<') {
                cursor = skip_balanced(&cleaned, cursor, b'<', b'>');
                cursor = skip_ws_and_doc_lines(&cleaned, cursor);
            }
            if let Some((trait_name, after_trait)) = read_ident(&cleaned, cursor)
                && trait_name == "Default"
            {
                let after = skip_ws_and_doc_lines(&cleaned, after_trait);
                if matches!(read_ident(&cleaned, after), Some(("for", _))) {
                    hits.push((line_number_at(&cleaned, i), "impl Default for ...".into()));
                }
            }
            i = next;
            continue;
        }
        i += cleaned[i..].chars().next().unwrap().len_utf8();
    }
    hits
}

fn find_json_schema_doc_comment_leaks(source: &str) -> Vec<(usize, String)> {
    let with_docs = strip_cfg_test_items(&sanitize_rust_source(source, true, true));
    let bytes = with_docs.as_bytes();
    let mut hits = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        // Track a contiguous block of doc comments and attributes preceding an item.
        if (bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/'))
            || (bytes[i] == b'#' && bytes.get(i + 1) == Some(&b'['))
        {
            let group_start = i;
            let mut cursor = i;
            let mut has_json_schema = false;
            let mut outer_doc_lines = Vec::new();
            loop {
                while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
                if bytes.get(cursor) == Some(&b'/')
                    && bytes.get(cursor + 1) == Some(&b'/')
                    && bytes.get(cursor + 2) == Some(&b'/')
                {
                    outer_doc_lines.push(line_number_at(&with_docs, cursor));
                    while cursor < bytes.len() && bytes[cursor] != b'\n' {
                        cursor += 1;
                    }
                    continue;
                }
                if bytes.get(cursor) == Some(&b'#') && bytes.get(cursor + 1) == Some(&b'[') {
                    let attr_end = skip_balanced(&with_docs, cursor + 1, b'[', b']');
                    let attr = &with_docs[cursor..attr_end];
                    let compact: String = attr.chars().filter(|c| !c.is_whitespace()).collect();
                    if compact.starts_with("#[derive(")
                        && (compact.contains("JsonSchema") && !compact.contains("JsonSchema_"))
                    {
                        has_json_schema = true;
                    }
                    cursor = attr_end;
                    continue;
                }
                break;
            }
            if has_json_schema {
                for line in outer_doc_lines {
                    hits.push((line, "outer `///` doc comment on JsonSchema item".into()));
                }
                // Scan inside `{ ... }` body of the struct/enum for any `///` lines.
                let mut body = cursor;
                while body < bytes.len() && bytes[body] != b'{' && bytes[body] != b';' {
                    body += 1;
                }
                if bytes.get(body) == Some(&b'{') {
                    let body_end = skip_balanced(&with_docs, body, b'{', b'}');
                    let mut scan = body;
                    while scan < body_end {
                        if bytes[scan] == b'/'
                            && bytes.get(scan + 1) == Some(&b'/')
                            && bytes.get(scan + 2) == Some(&b'/')
                        {
                            hits.push((
                                line_number_at(&with_docs, scan),
                                "field/variant `///` doc comment inside JsonSchema item".into(),
                            ));
                            while scan < body_end && bytes[scan] != b'\n' {
                                scan += 1;
                            }
                        } else {
                            scan += 1;
                        }
                    }
                    i = body_end;
                    continue;
                }
            }
            i = cursor.max(group_start + 1);
            continue;
        }
        i += with_docs[i..].chars().next().unwrap().len_utf8();
    }
    hits
}

fn production_rust_files(root: &Path, dirs: &[&str]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for dir in dirs {
        let full = root.join(dir);
        for file in sorted_files_with_extension(&full, "rs") {
            let rel = file.strip_prefix(root).unwrap_or(&file);
            let is_test_module = rel
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n == "tests.rs" || n.ends_with("_tests.rs"))
                || rel
                    .components()
                    .any(|c| c.as_os_str() == "tests");
            if !is_test_module {
                files.push(file);
            }
        }
    }
    files.sort();
    files
}

#[test]
fn production_code_forbids_public_validators_and_cfg_test_pub_widenings() {
    let root = repo_root();
    let files = production_rust_files(
        root,
        &["contracts/src", "storage/src", "inference/src", "src"],
    );
    assert!(!files.is_empty(), "expected production Rust source files");

    let mut violations = Vec::new();
    for path in files {
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        let rel = path.strip_prefix(root).unwrap_or(&path);
        for (line, hit) in find_forbidden_public_validators(&source) {
            violations.push(format!(
                "{}:{line}: forbidden public validator `{hit}` (I-2 requires consuming T<Unchecked> -> T<Checked>)",
                rel.display()
            ));
        }
        for (line, snippet) in find_cfg_test_pub_widenings(&source) {
            violations.push(format!(
                "{}:{line}: forbidden `#[cfg(test)] pub` visibility widening `{snippet}` (I-2)",
                rel.display()
            ));
        }
    }
    assert!(
        violations.is_empty(),
        "I-2 validation boundary violations:\n{}",
        violations.join("\n")
    );
}

#[test]
fn lower_crates_stay_business_neutral_and_runtime_forbids_sha2_and_new_mutexes() {
    const FORBIDDEN_DOMAIN_TERMS: &[&str] = &[
        "NEKOS_WRITER",
        "Nekopara",
        "nekopara",
        "revision direction",
        "DramaState",
        "DramaConfig",
        "RunningGag",
        "ContinuityAudit",
        "ExpressionTask",
        "CharacterWish",
    ];
    const LEGACY_MEMORY_OWNER_LOCK: &str = "storage/src/session_owner.rs";

    let root = repo_root();

    // 1. Business neutrality in lower crates (I-1).
    let mut violations = Vec::new();
    for path in production_rust_files(root, &["contracts/src", "storage/src", "inference/src"]) {
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        let rel = path.strip_prefix(root).unwrap_or(&path);
        let code_and_strings = strip_cfg_test_items(&sanitize_rust_source(&source, false, false));
        for (idx, line) in code_and_strings.lines().enumerate() {
            for &term in FORBIDDEN_DOMAIN_TERMS {
                if line.contains(term) {
                    violations.push(format!(
                        "{}:{}: forbidden business domain term `{term}` in lower crate (I-1)",
                        rel.display(),
                        idx + 1
                    ));
                }
            }
        }
    }

    // 2. No `sha2` dependency in runtime crates (I-12 approval gate).
    for manifest in [
        "Cargo.toml",
        "contracts/Cargo.toml",
        "storage/Cargo.toml",
        "storage-schema/Cargo.toml",
        "inference/Cargo.toml",
        "windows-isolation/Cargo.toml",
    ] {
        let path = root.join(manifest);
        let content = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        let parsed: toml::Value = toml::from_str(&content)
            .unwrap_or_else(|error| panic!("failed to parse {}: {error}", path.display()));
        for section in ["dependencies", "build-dependencies"] {
            if parsed
                .get(section)
                .and_then(toml::Value::as_table)
                .is_some_and(|table| table.contains_key("sha2"))
            {
                violations.push(format!(
                    "{manifest}: forbidden `sha2` in [{section}] without explicit user approval (I-12)"
                ));
            }
        }
    }

    // 3. No unapproved new production Mutex/RwLock (development.md concurrency rule).
    for path in production_rust_files(
        root,
        &["contracts/src", "storage/src", "inference/src", "src"],
    ) {
        let rel = path.strip_prefix(root).unwrap_or(&path);
        if rel == Path::new(LEGACY_MEMORY_OWNER_LOCK) {
            continue;
        }
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        for (line, ident) in find_ident_occurrences(&source, &["Mutex", "RwLock"]) {
            violations.push(format!(
                "{}:{line}: unapproved production `{ident}` (new production mutex requires explicit user approval per development.md)",
                rel.display()
            ));
        }
    }

    assert!(
        violations.is_empty(),
        "Architecture / neutrality / concurrency hygiene violations:\n{}",
        violations.join("\n")
    );
}

#[test]
fn production_config_modules_forbid_default_and_serde_default() {
    let root = repo_root();
    let mut config_files = production_rust_files(root, &["src/config"]);
    config_files.push(root.join("src/orchestrator/config.rs"));
    config_files.push(root.join("src/components/planning/drama/config.rs"));
    config_files.push(root.join("src/components/expression_tasks/config.rs"));
    for dir in [
        "src/components/options/config",
        "src/components/planning/config",
        "src/components/review/config",
        "src/components/writing/config",
    ] {
        config_files.extend(production_rust_files(root, &[dir]));
    }
    config_files.sort();
    config_files.dedup();

    let mut violations = Vec::new();
    for path in config_files {
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        let rel = path.strip_prefix(root).unwrap_or(&path);
        for (line, hit) in find_config_default_violations(&source) {
            violations.push(format!(
                "{}:{line}: forbidden `{hit}` in config module (I-4)",
                rel.display()
            ));
        }
    }
    assert!(
        violations.is_empty(),
        "I-4 explicit configuration violations:\n{}",
        violations.join("\n")
    );
}

#[test]
fn json_schema_types_forbid_doc_comment_leaks() {
    let root = repo_root();
    let mut violations = Vec::new();
    for path in production_rust_files(root, &["src", "inference/src"]) {
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        let rel = path.strip_prefix(root).unwrap_or(&path);
        for (line, hit) in find_json_schema_doc_comment_leaks(&source) {
            violations.push(format!(
                "{}:{line}: {hit} (I-4 / development.md forbids `///` comments on JsonSchema types)",
                rel.display()
            ));
        }
    }
    assert!(
        violations.is_empty(),
        "I-4 JsonSchema doc-comment leak violations:\n{}",
        violations.join("\n")
    );
}

#[cfg(test)]
mod helper_tests {
    use super::{
        extract_markdown_links, find_cfg_test_pub_widenings, find_config_default_violations,
        find_docs_index_and_layout_violations, find_forbidden_public_validators,
        find_ident_occurrences, find_json_schema_doc_comment_leaks, is_bundled_release_path,
        is_canonical_candidate_id, normalize_relative_markdown_target,
    };
    use std::collections::BTreeSet;
    use std::path::Path;

    #[test]
    fn bundled_release_path_allowlist_matches_packaging_boundary() {
        for allowed in [
            "runtime.toml",
            "content/nekopara/planning.toml",
            "content/nekopara/writing.toml",
            "content/nekopara/review.toml",
            "content/nekopara/options.toml",
            "LICENSE",
            "content/nekopara/LICENSE.md",
            "docs/user/quickstart.md",
            "content/nekopara/catalogs/drama-facets.json",
            "content/nekopara/scenes/README.md",
            "content/nekopara/scenes/la-soleil-friday.toml",
            "content/nekopara/assets/characters/v1/shigure.png",
            "content/nekopara/assets/characters/v1/manifest.json",
        ] {
            assert!(
                is_bundled_release_path(Path::new(allowed)),
                "expected bundled path to be allowed: {allowed}"
            );
        }
        for rejected in [
            "README.md",
            "AGENTS.md",
            "docs/README.md",
            "docs/dev/overview.md",
            "docs/reference/characterization-evidence.json",
            "content/nekopara/eval/scenes/eval-shigure-bed-stance.toml",
            "content/nekopara/assets/characters/v1-internal/shigure.png",
            "content/nekopara/assets/characters/v1/extra.png",
            "content/nekopara/authoring/la-soleil.md",
            "src/lib.rs",
            "contracts/Cargo.toml",
            "storage-migrate/README.md",
            "tools/README.md",
        ] {
            assert!(
                !is_bundled_release_path(Path::new(rejected)),
                "expected repo-only path to be rejected: {rejected}"
            );
        }
    }

    #[test]
    fn canonical_candidate_id_rejects_batch_prefixes_and_three_segments() {
        assert!(is_canonical_candidate_id("vanilla_chocola:join_interest"));
        assert!(is_canonical_candidate_id("shigure_player:sweet_1"));
        assert!(!is_canonical_candidate_id(
            "four_facets:vanilla_chocola:join"
        ));
        assert!(!is_canonical_candidate_id("next_five:azuki_coconut:dare"));
        assert!(!is_canonical_candidate_id("chocola:join_interest"));
        assert!(!is_canonical_candidate_id("azuki_coconut:dare:extra"));
        assert!(!is_canonical_candidate_id("azuki_coconut_maple:dare"));
        assert!(!is_canonical_candidate_id("Azuki_coconut:dare"));
        assert!(!is_canonical_candidate_id("azuki_coconut:"));
    }

    #[test]
    fn markdown_link_extractor_handles_inline_code_fences_titles_and_ref_defs() {
        let md = "\
```triple-backtick inline code``` at line start does NOT open an unclosed fence!
See [`tools/`](../tools/README.md) and `[ignored](missing.md)`.
Also check [titled](docs/architecture/runtime.md \"Runtime (v6\") and [angle](<scenes/README.md#top>).

```markdown
[also_ignored](does_not_exist.md)
[ignored_ref]: still_missing.md
```

Wrapped [multi-line
link](docs/README.md#top) and [anchor](#section) and [web](https://example.com).

[ref_doc]: storage-migrate/README.md
[^footnote]: Not a file path link.
";
        let links = extract_markdown_links(md);
        let resolved: Vec<_> = links
            .iter()
            .filter_map(|(_, target)| normalize_relative_markdown_target(target))
            .collect();
        assert_eq!(
            resolved,
            vec![
                "../tools/README.md",
                "docs/architecture/runtime.md",
                "scenes/README.md",
                "docs/README.md",
                "storage-migrate/README.md",
            ]
        );
    }

    #[test]
    fn static_source_guards_catch_violations_and_ignore_comments_strings_and_cfg_test() {
        let sample = r#"
// pub fn validate_comment(&self) {}
const TEXT: &str = "pub fn is_valid(&self) -> bool { true } Mutex";
pub(crate) fn validate_internal(&self) {}
pub fn validate_public(&self) {}
pub async fn valid_indices() {}
pub const fn is_valid(self) -> bool { true }

#[cfg(test)]
pub(crate) fn test_bypass() {}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    pub fn validate_test_only(&self) {}
}
"#;
        let validators = find_forbidden_public_validators(sample);
        assert_eq!(validators.len(), 3, "{validators:?}");
        assert_eq!(validators[0].1, "pub fn validate_public");
        assert_eq!(validators[1].1, "pub fn valid_indices");
        assert_eq!(validators[2].1, "pub fn is_valid");

        let widenings = find_cfg_test_pub_widenings(sample);
        assert_eq!(widenings.len(), 1, "{widenings:?}");
        assert!(widenings[0].1.starts_with("pub(crate) fn test_bypass"));

        assert!(find_ident_occurrences(sample, &["Mutex", "RwLock"]).is_empty());

        let with_prod_mutex = "struct S<'a> { m: std::sync::Mutex<&'a str>, c: '\\'' }";
        assert_eq!(
            find_ident_occurrences(with_prod_mutex, &["Mutex", "RwLock"]).len(),
            1
        );

        let config_sample = "
#[derive(Default)]
pub(super) struct InternalCache { count: usize }

#[derive(Default)]
pub struct BadConfig { enabled: bool }

#[derive(Deserialize)]
struct BadRaw {
    #[serde(default)]
    retries: usize,
}

impl Default for BadRaw {
    fn default() -> Self { Self { retries: 0 } }
}
";
        let config_hits = find_config_default_violations(config_sample);
        assert_eq!(config_hits.len(), 3, "{config_hits:?}");

        let schema_sample = "
// Allowed normal comment.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct CleanWire {
    // Field note that does not leak.
    value: String,
}

/// Outer leak.
#[derive(Debug, Deserialize, JsonSchema)]
struct LeakyWire {
    /// Field leak.
    value: String,
}
";
        let schema_hits = find_json_schema_doc_comment_leaks(schema_sample);
        assert_eq!(schema_hits.len(), 2, "{schema_hits:?}");
    }

    #[test]
    fn docs_layout_and_index_guard_catches_unindexed_files_and_unexpected_subdirs() {
        let docs: Vec<String> = [
            "README.md",
            "user/quickstart.md",
            "dev/overview.md",
            "dev/decisions/backend-isolation.md",
            "dev/decisions/orphan-decision.md",
            "dev/authoring/stray.md",
            "dev/decisions/nested/deep.md",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let indexed: BTreeSet<String> = [
            "user/quickstart.md",
            "dev/overview.md",
            "dev/decisions/backend-isolation.md",
            "dev/authoring/stray.md",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();

        let violations = find_docs_index_and_layout_violations(&docs, &indexed);
        assert_eq!(violations.len(), 4, "{violations:?}");
        assert!(
            violations
                .iter()
                .any(|v| v.contains("docs/dev/decisions/orphan-decision.md") && v.contains("not linked"))
        );
        assert!(
            violations
                .iter()
                .any(|v| v.contains("docs/dev/authoring/stray.md") && v.contains("unexpected docs layout"))
        );
        assert!(
            violations
                .iter()
                .any(|v| v.contains("docs/dev/decisions/nested/deep.md") && v.contains("unexpected docs layout"))
        );
        assert!(
            violations
                .iter()
                .any(|v| v.contains("docs/dev/decisions/nested/deep.md") && v.contains("not linked"))
        );
    }
}
