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

    let scenes_dir = root.join("scenes");
    let mut scene_files = Vec::new();
    for entry in std::fs::read_dir(&scenes_dir).unwrap() {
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
    let candidates_path = root.join("prompts/drama-characterizations.json");
    let groups_path = root.join("prompts/relationship-groups.json");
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
            facets_path: Some(&root.join("prompts/drama-facets.json")),
            characterizations_path: Some(&root.join("prompts/drama-characterizations.json")),
            groups_path: Some(&root.join("prompts/relationship-groups.json")),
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
        root.join("storage-migrate/README.md"),
        root.join("scenes/README.md"),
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

/// Match the exact file set packaged by `scripts/package-linux-gnu.sh`.
fn is_bundled_release_path(rel_target: &Path) -> bool {
    const BUNDLED_FILES: &[&str] = &[
        "runtime.toml",
        "planning.toml",
        "writing.toml",
        "review.toml",
        "options.toml",
        "LICENSE",
        "scenes/README.md",
    ];
    if BUNDLED_FILES
        .iter()
        .any(|allowed| rel_target == Path::new(allowed))
    {
        return true;
    }
    if rel_target.starts_with("docs/user") || rel_target.starts_with("prompts") {
        return true;
    }
    if rel_target.parent() == Some(Path::new("scenes"))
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
    assert!(!bundled_markdown.is_empty(), "expected docs/user/**/*.md files");
    bundled_markdown.push(root.join("scenes/README.md"));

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

#[cfg(test)]
mod helper_tests {
    use super::{
        extract_markdown_links, is_bundled_release_path, is_canonical_candidate_id,
        normalize_relative_markdown_target,
    };
    use std::path::Path;

    #[test]
    fn bundled_release_path_allowlist_matches_packaging_boundary() {
        for allowed in [
            "runtime.toml",
            "planning.toml",
            "writing.toml",
            "review.toml",
            "options.toml",
            "LICENSE",
            "docs/user/quickstart.md",
            "prompts/drama-facets.json",
            "scenes/README.md",
            "scenes/la-soleil-friday.toml",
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
            "scenes/eval-shigure-bed-stance.toml",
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
}
