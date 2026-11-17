//! Characterization evidence store and hygiene validation utilities.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CandidateEvidence {
    pub id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_assessment_scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portability: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FacetInterpretation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facet_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<Vec<String>>,
}

impl FacetInterpretation {
    #[must_use]
    pub fn entry_id(&self) -> &str {
        self.id
            .as_deref()
            .or(self.facet_id.as_deref())
            .unwrap_or("")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuideInterpretation {
    pub id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub characters: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcerptLine {
    pub line: usize,
    pub speaker: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceExcerpt {
    pub id: String,
    pub file: String,
    pub start_line: usize,
    pub end_line: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    pub excerpt: Vec<ExcerptLine>,
    pub transcript_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CharacterizationEvidenceFile {
    pub schema_version: u32,
    pub purpose: String,
    pub limits: Vec<String>,
    pub candidates: Vec<CandidateEvidence>,
    pub facet_interpretations: Vec<FacetInterpretation>,
    pub sources: BTreeMap<String, SourceExcerpt>,
    pub guide_interpretations: Vec<GuideInterpretation>,
}

impl CharacterizationEvidenceFile {
    pub fn load_from_path(path: &Path) -> Result<Self, String> {
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        serde_json::from_str(&raw).map_err(|e| format!("failed to parse {}: {e}", path.display()))
    }

    pub fn save_to_path(&self, path: &Path) -> Result<(), String> {
        let mut serialized = serde_json::to_string_pretty(self)
            .map_err(|e| format!("failed to serialize evidence: {e}"))?;
        serialized.push('\n');
        fs::write(path, serialized).map_err(|e| format!("failed to write {}: {e}", path.display()))
    }
}

/// Compute start and end line numbers (1-based) for each item in the formatted JSON file.
#[must_use]
pub fn compute_entry_line_ranges(raw_json: &str) -> BTreeMap<String, (usize, usize)> {
    let mut ranges = BTreeMap::new();
    let mut in_section: Option<&str> = None;
    let mut entry_start: Option<usize> = None;
    let mut current_id: Option<String> = None;

    for (line_idx, line) in raw_json.lines().enumerate() {
        let line_no = line_idx + 1;

        if line.starts_with("  \"candidates\": [") {
            in_section = Some("candidates");
        } else if line.starts_with("  \"facet_interpretations\": [") {
            in_section = Some("facet_interpretations");
        } else if line.starts_with("  \"guide_interpretations\": [") {
            in_section = Some("guide_interpretations");
        } else if line.starts_with("  \"sources\": {") {
            in_section = Some("sources");
        } else if line.starts_with("  ]") || line.starts_with("  }") {
            in_section = None;
        } else if let Some(sec) = in_section {
            if sec == "sources" {
                if line.starts_with("    \"")
                    && line.contains("\": {")
                    && let Some(start_quote) = line.find('\"')
                    && let Some(end_quote) = line[start_quote + 1..].find('\"')
                {
                    let key = &line[start_quote + 1..start_quote + 1 + end_quote];
                    entry_start = Some(line_no);
                    current_id = Some(key.to_string());
                } else if (line.starts_with("    }") || line.starts_with("    },"))
                    && let (Some(start), Some(id)) = (entry_start.take(), current_id.take())
                {
                    ranges.insert(id, (start, line_no));
                }
            } else if line.starts_with("    {") {
                entry_start = Some(line_no);
                current_id = None;
            } else if (line.starts_with("      \"id\":")
                || (sec == "facet_interpretations" && line.starts_with("      \"facet_id\":")))
                && current_id.is_none()
                && let Some(colon) = line.find(':')
            {
                let val = line[colon + 1..].trim().trim_matches(['\"', ',']);
                current_id = Some(val.to_string());
            } else if (line.starts_with("    }") || line.starts_with("    },"))
                && let (Some(start), Some(id)) = (entry_start.take(), current_id.take())
            {
                ranges.insert(id, (start, line_no));
            }
        }
    }

    ranges
}

#[derive(Debug, Clone)]
pub struct ListEntry {
    pub section: &'static str,
    pub id: String,
    pub start_line: usize,
    pub end_line: usize,
    pub summary: String,
}

fn truncate_summary(s: &str, max_len: usize) -> String {
    let clean = s.lines().next().unwrap_or("").trim();
    if clean.chars().count() <= max_len {
        clean.to_string()
    } else {
        let truncated: String = clean.chars().take(max_len).collect();
        format!("{truncated}...")
    }
}

fn character_alias_matches(pattern: &str, candidate_text: &str) -> bool {
    let pat_lower = pattern.to_lowercase();
    let text_lower = candidate_text.to_lowercase();
    if text_lower.contains(&pat_lower) {
        return true;
    }
    let pairs: &[(&[&str], &[&str])] = &[
        (&["chocola", "syo"], &["巧克力"]),
        (&["vanilla", "vani", "bani"], &["香草"]),
        (&["coconut", "koko"], &["椰子"]),
        (&["azuki"], &["红豆"]),
        (&["maple"], &["枫"]),
        (&["cinnamon", "shina"], &["桂"]),
        (&["shigure", "sigu"], &["时雨"]),
        (&["kashou"], &["嘉祥"]),
        (&["milk"], &["牛奶"]),
    ];

    for (latin, cjk) in pairs {
        let matches_pat = latin.iter().any(|&l| pat_lower.contains(l))
            || cjk.iter().any(|&c| pattern.contains(c));
        if matches_pat
            && (latin.iter().any(|&l| text_lower.contains(l))
                || cjk.iter().any(|&c| candidate_text.contains(c)))
        {
            return true;
        }
    }

    false
}

/// List evidence entries matching optional character and query filters.
#[must_use]
pub fn list_entries(
    evidence: &CharacterizationEvidenceFile,
    line_ranges: &BTreeMap<String, (usize, usize)>,
    character_filter: Option<&str>,
    query_filter: Option<&str>,
) -> Vec<ListEntry> {
    let mut results = Vec::new();

    let matches_filter = |id: &str, extra: &str| -> bool {
        if character_filter.is_some_and(|cf| {
            !character_alias_matches(cf, id) && !character_alias_matches(cf, extra)
        }) {
            return false;
        }
        if query_filter.is_some_and(|qf| {
            let q_lower = qf.to_lowercase();
            !id.to_lowercase().contains(&q_lower) && !extra.to_lowercase().contains(&q_lower)
        }) {
            return false;
        }
        true
    };

    for item in &evidence.candidates {
        let summary = item
            .portability
            .as_deref()
            .or(item.source_assessment_scope.as_deref())
            .unwrap_or("");
        if matches_filter(&item.id, summary) {
            let (start, end) = line_ranges.get(&item.id).copied().unwrap_or((0, 0));
            results.push(ListEntry {
                section: "candidates",
                id: item.id.clone(),
                start_line: start,
                end_line: end,
                summary: truncate_summary(summary, 80),
            });
        }
    }

    for item in &evidence.facet_interpretations {
        let fid = item.entry_id();
        let summary = item.reason.as_deref().unwrap_or("");
        let cand = item.candidate.as_deref().unwrap_or("");
        let combined = format!("{summary} {cand}");
        if matches_filter(fid, &combined) {
            let (start, end) = line_ranges.get(fid).copied().unwrap_or((0, 0));
            results.push(ListEntry {
                section: "facet_interpretations",
                id: fid.to_string(),
                start_line: start,
                end_line: end,
                summary: truncate_summary(summary, 80),
            });
        }
    }

    for item in &evidence.guide_interpretations {
        let summary = item.reason.as_deref().unwrap_or("");
        let chars = item.characters.join(" ");
        let combined = format!("{summary} {chars}");
        if matches_filter(&item.id, &combined) {
            let (start, end) = line_ranges.get(&item.id).copied().unwrap_or((0, 0));
            results.push(ListEntry {
                section: "guide_interpretations",
                id: item.id.clone(),
                start_line: start,
                end_line: end,
                summary: truncate_summary(summary, 80),
            });
        }
    }

    for item in evidence.sources.values() {
        let topic = item.topic.as_deref().unwrap_or("");
        let file_info = format!("{}:{}..{}", item.file, item.start_line, item.end_line);
        let combined = format!("{topic} {file_info}");
        if matches_filter(&item.id, &combined) {
            let (start, end) = line_ranges.get(&item.id).copied().unwrap_or((0, 0));
            let display_summary = if topic.is_empty() {
                file_info
            } else {
                format!("[{file_info}] {topic}")
            };
            results.push(ListEntry {
                section: "sources",
                id: item.id.clone(),
                start_line: start,
                end_line: end,
                summary: truncate_summary(&display_summary, 80),
            });
        }
    }

    results
}

/// Format the details of the requested IDs for output.
#[must_use]
pub fn show_entries(
    evidence: &CharacterizationEvidenceFile,
    ids: &[String],
    with_sources: bool,
) -> String {
    let mut out = String::new();

    for id in ids {
        let mut found = false;

        if let Some(cand) = evidence.candidates.iter().find(|c| c.id == *id) {
            found = true;
            let _ = writeln!(out, "=== Candidate: {} ===", cand.id);
            if let Some(p) = &cand.portability {
                let _ = writeln!(out, "Portability: {p}");
            }
            if let Some(s) = &cand.source_assessment_scope {
                let _ = writeln!(out, "Scope: {s}");
            }
            let _ = writeln!(out, "Source refs ({}):", cand.source_refs.len());
            for r in &cand.source_refs {
                let _ = writeln!(out, "  - {r}");
            }
            if with_sources {
                for r in &cand.source_refs {
                    if let Some(src) = evidence.sources.get(r) {
                        out.push_str(&format_source_excerpt(src));
                    }
                }
            }
            out.push('\n');
        }

        if let Some(facet) = evidence
            .facet_interpretations
            .iter()
            .find(|f| f.entry_id() == *id)
        {
            found = true;
            let _ = writeln!(out, "=== Facet Interpretation: {} ===", facet.entry_id());
            if let Some(c) = &facet.candidate {
                let _ = writeln!(out, "Candidate: {c}");
            }
            if let Some(r) = &facet.reason {
                let _ = writeln!(out, "Reason: {r}");
            }
            if let Some(limits) = &facet.limits {
                out.push_str("Limits:\n");
                for l in limits {
                    let _ = writeln!(out, "  - {l}");
                }
            }
            let _ = writeln!(out, "Source refs ({}):", facet.source_refs.len());
            for r in &facet.source_refs {
                let _ = writeln!(out, "  - {r}");
            }
            if with_sources {
                for r in &facet.source_refs {
                    if let Some(src) = evidence.sources.get(r) {
                        out.push_str(&format_source_excerpt(src));
                    }
                }
            }
            out.push('\n');
        }

        if let Some(guide) = evidence.guide_interpretations.iter().find(|g| g.id == *id) {
            found = true;
            let _ = writeln!(out, "=== Guide Interpretation: {} ===", guide.id);
            if !guide.characters.is_empty() {
                let _ = writeln!(out, "Characters: {}", guide.characters.join(", "));
            }
            if let Some(r) = &guide.reason {
                let _ = writeln!(out, "Reason: {r}");
            }
            if let Some(limits) = &guide.limits {
                out.push_str("Limits:\n");
                for l in limits {
                    let _ = writeln!(out, "  - {l}");
                }
            }
            let _ = writeln!(out, "Source refs ({}):", guide.source_refs.len());
            for r in &guide.source_refs {
                let _ = writeln!(out, "  - {r}");
            }
            if with_sources {
                for r in &guide.source_refs {
                    if let Some(src) = evidence.sources.get(r) {
                        out.push_str(&format_source_excerpt(src));
                    }
                }
            }
            out.push('\n');
        }

        if let Some(src) = evidence.sources.get(id) {
            found = true;
            out.push_str(&format_source_excerpt(src));
            out.push('\n');
        }

        if !found {
            let _ = writeln!(out, "Error: entry '{id}' not found in evidence catalog.\n");
        }
    }

    out
}

fn format_source_excerpt(src: &SourceExcerpt) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "--- Source: {} ---", src.id);
    let _ = writeln!(
        out,
        "File: {} (Lines {}-{})",
        src.file, src.start_line, src.end_line
    );
    if let Some(topic) = &src.topic {
        let _ = writeln!(out, "Topic: {topic}");
    }
    let _ = writeln!(out, "SHA256: {}", src.transcript_sha256);
    let _ = writeln!(out, "Excerpt ({} lines):", src.excerpt.len());
    for line in &src.excerpt {
        let spk = if line.speaker.is_empty() {
            String::new()
        } else {
            format!("{}: ", line.speaker)
        };
        let _ = writeln!(out, "  {:>4} | {}{}", line.line, spk, line.text);
    }
    out
}

/// Parse a flexible line specification string (e.g. "150-171", "150..171", "150,151,152", "150-155,160-165").
pub fn parse_lines_spec(spec: &str) -> Result<Vec<usize>, String> {
    let mut lines = BTreeSet::new();
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((start_str, end_str)) = part.split_once("..") {
            let start: usize = start_str
                .trim()
                .parse()
                .map_err(|e| format!("invalid line start '{start_str}': {e}"))?;
            let end: usize = end_str
                .trim()
                .parse()
                .map_err(|e| format!("invalid line end '{end_str}': {e}"))?;
            if start > end {
                return Err(format!("line range start {start} > end {end}"));
            }
            for l in start..=end {
                lines.insert(l);
            }
        } else if let Some((start_str, end_str)) = part.split_once('-') {
            let start: usize = start_str
                .trim()
                .parse()
                .map_err(|e| format!("invalid line start '{start_str}': {e}"))?;
            let end: usize = end_str
                .trim()
                .parse()
                .map_err(|e| format!("invalid line end '{end_str}': {e}"))?;
            if start > end {
                return Err(format!("line range start {start} > end {end}"));
            }
            for l in start..=end {
                lines.insert(l);
            }
        } else {
            let line: usize = part
                .parse()
                .map_err(|e| format!("invalid line number '{part}': {e}"))?;
            lines.insert(line);
        }
    }
    if lines.is_empty() {
        return Err("no lines specified in line range".into());
    }
    Ok(lines.into_iter().collect())
}

/// Extract speaker and dialogue columns from TSV line headers.
fn detect_tsv_columns(header_line: &str) -> Result<(usize, usize), String> {
    let cols: Vec<&str> = header_line
        .trim_end_matches(['\r', '\n'])
        .split('\t')
        .collect();
    let speaker_col = cols
        .iter()
        .position(|&c| c.eq_ignore_ascii_case("name"))
        .ok_or_else(|| format!("TSV header missing 'Name' column: {cols:?}"))?;
    let text_col = cols
        .iter()
        .position(|&c| c.eq_ignore_ascii_case("dialogue"))
        .ok_or_else(|| format!("TSV header missing 'Dialogue' column: {cols:?}"))?;
    Ok((speaker_col, text_col))
}

/// Compute SHA-256 of file bytes.
pub fn file_sha256(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    Ok(format!("{:x}", hasher.finalize()))
}

/// Extract excerpt from a TSV file for the given 1-based line numbers.
pub fn extract_tsv_excerpt(
    tsv_path: &Path,
    line_numbers: &[usize],
) -> Result<(Vec<ExcerptLine>, String), String> {
    let content = fs::read_to_string(tsv_path)
        .map_err(|e| format!("failed to read TSV {}: {e}", tsv_path.display()))?;
    let all_lines: Vec<&str> = content.lines().collect();
    if all_lines.is_empty() {
        return Err(format!("TSV {} is empty", tsv_path.display()));
    }

    let (speaker_col, text_col) = detect_tsv_columns(all_lines[0])?;
    let sha256 = file_sha256(tsv_path)?;

    let mut excerpt = Vec::new();
    for &line_no in line_numbers {
        if line_no < 2 {
            return Err(format!(
                "line {line_no} is header or invalid (data starts at line 2)"
            ));
        }
        if line_no > all_lines.len() {
            return Err(format!(
                "line {line_no} exceeds TSV line count ({}) in {}",
                all_lines.len(),
                tsv_path.display()
            ));
        }
        let row: Vec<&str> = all_lines[line_no - 1].split('\t').collect();
        let speaker = row.get(speaker_col).copied().unwrap_or("").to_string();
        let text = row.get(text_col).copied().unwrap_or("").to_string();
        excerpt.push(ExcerptLine {
            line: line_no,
            speaker,
            text,
        });
    }

    Ok((excerpt, sha256))
}

/// Upsert a source entry into the characterization evidence file.
pub fn upsert_source(
    evidence_path: &Path,
    id: &str,
    tsv_path: &Path,
    lines_spec: &str,
    topic: &str,
) -> Result<SourceExcerpt, String> {
    let line_numbers = parse_lines_spec(lines_spec)?;
    let start_line = *line_numbers.first().unwrap();
    let end_line = *line_numbers.last().unwrap();

    let (excerpt, sha256) = extract_tsv_excerpt(tsv_path, &line_numbers)?;

    // Normalize relative path for JSON representation (e.g. "raw_transcripts/v17763_zh.tsv")
    let file_str = tsv_path.to_string_lossy();
    let clean_file = if let Some(idx) = file_str.find("raw_transcripts/") {
        file_str[idx..].to_string()
    } else {
        file_str.to_string()
    };

    let source = SourceExcerpt {
        id: id.to_string(),
        file: clean_file,
        start_line,
        end_line,
        topic: if topic.is_empty() {
            None
        } else {
            Some(topic.to_string())
        },
        excerpt,
        transcript_sha256: sha256,
    };

    let mut evidence = CharacterizationEvidenceFile::load_from_path(evidence_path)?;
    evidence.sources.insert(id.to_string(), source.clone());
    evidence.save_to_path(evidence_path)?;

    Ok(source)
}

fn ensure_known_sources(
    evidence: &CharacterizationEvidenceFile,
    owner_kind: &str,
    owner_id: &str,
    refs: &[String],
) -> Result<(), String> {
    for r in refs {
        if !evidence.sources.contains_key(r) {
            return Err(format!(
                "{owner_kind} '{owner_id}' references unknown source '{r}' (upsert-source first)"
            ));
        }
    }
    Ok(())
}

/// Insert or update a candidate entry in `.candidates`.
/// When updating an existing candidate, `None` fields preserve existing values.
pub fn upsert_candidate(
    evidence_path: &Path,
    id: &str,
    source_refs: Option<Vec<String>>,
    portability: Option<String>,
    scope: Option<String>,
) -> Result<CandidateEvidence, String> {
    if id.trim().is_empty() {
        return Err("candidate id must not be empty".into());
    }
    let mut evidence = CharacterizationEvidenceFile::load_from_path(evidence_path)?;
    if let Some(refs) = &source_refs {
        ensure_known_sources(&evidence, "candidate", id, refs)?;
    }

    let updated = if let Some(existing) = evidence.candidates.iter_mut().find(|c| c.id == id) {
        if let Some(refs) = source_refs {
            existing.source_refs = refs;
        }
        if let Some(port) = portability {
            existing.portability = (!port.is_empty()).then_some(port);
        }
        if let Some(sc) = scope {
            existing.source_assessment_scope = (!sc.is_empty()).then_some(sc);
        }
        existing.clone()
    } else {
        let entry = CandidateEvidence {
            id: id.to_string(),
            source_refs: source_refs.unwrap_or_default(),
            source_assessment_scope: scope.filter(|s| !s.is_empty()),
            portability: portability.filter(|p| !p.is_empty()),
        };
        evidence.candidates.push(entry.clone());
        entry
    };

    evidence.save_to_path(evidence_path)?;
    Ok(updated)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RemoveCandidatesResult {
    pub removed_candidates: Vec<String>,
    pub pruned_sources: Vec<String>,
}

/// Remove one or more candidate entries from `.candidates`.
/// When `prune_orphan_sources` is true, any source previously referenced by the removed candidates
/// that is no longer referenced by any remaining candidate, facet interpretation, or guide interpretation is deleted.
pub fn remove_candidates(
    evidence_path: &Path,
    ids: &[String],
    prune_orphan_sources: bool,
) -> Result<RemoveCandidatesResult, String> {
    if ids.is_empty() {
        return Err("no candidate IDs specified for removal".into());
    }
    let mut evidence = CharacterizationEvidenceFile::load_from_path(evidence_path)?;
    let requested: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
    let existing_ids: BTreeSet<&str> = evidence.candidates.iter().map(|c| c.id.as_str()).collect();

    for &req in &requested {
        if !existing_ids.contains(req) {
            return Err(format!("candidate '{req}' not found in evidence catalog"));
        }
    }

    let mut candidate_sources = BTreeSet::new();
    let mut removed_candidates = Vec::new();
    evidence.candidates.retain(|c| {
        if requested.contains(c.id.as_str()) {
            removed_candidates.push(c.id.clone());
            for r in &c.source_refs {
                candidate_sources.insert(r.clone());
            }
            false
        } else {
            true
        }
    });

    let mut pruned_sources = Vec::new();
    if prune_orphan_sources && !candidate_sources.is_empty() {
        let mut still_referenced = BTreeSet::new();
        for c in &evidence.candidates {
            still_referenced.extend(c.source_refs.iter().cloned());
        }
        for f in &evidence.facet_interpretations {
            still_referenced.extend(f.source_refs.iter().cloned());
        }
        for g in &evidence.guide_interpretations {
            still_referenced.extend(g.source_refs.iter().cloned());
        }

        for src_id in candidate_sources {
            if !still_referenced.contains(&src_id) && evidence.sources.remove(&src_id).is_some() {
                pruned_sources.push(src_id);
            }
        }
    }

    evidence.save_to_path(evidence_path)?;
    Ok(RemoveCandidatesResult {
        removed_candidates,
        pruned_sources,
    })
}

/// Insert or update a facet interpretation entry in `.facet_interpretations`.
/// When updating an existing entry, `None` fields preserve existing values.
pub fn upsert_facet_interpretation(
    evidence_path: &Path,
    id: &str,
    candidate: Option<String>,
    source_refs: Option<Vec<String>>,
    reason: Option<String>,
    limits: Option<Vec<String>>,
) -> Result<FacetInterpretation, String> {
    if id.trim().is_empty() {
        return Err("facet interpretation id must not be empty".into());
    }
    let mut evidence = CharacterizationEvidenceFile::load_from_path(evidence_path)?;
    if let Some(refs) = &source_refs {
        ensure_known_sources(&evidence, "facet interpretation", id, refs)?;
    }

    let updated = if let Some(existing) = evidence
        .facet_interpretations
        .iter_mut()
        .find(|f| f.entry_id() == id)
    {
        if let Some(cand) = candidate {
            existing.candidate = (!cand.is_empty()).then_some(cand);
        }
        if let Some(refs) = source_refs {
            existing.source_refs = refs;
        }
        if let Some(rsn) = reason {
            existing.reason = (!rsn.is_empty()).then_some(rsn);
        }
        if let Some(lims) = limits {
            existing.limits = (!lims.is_empty()).then_some(lims);
        }
        existing.clone()
    } else {
        let entry = FacetInterpretation {
            id: Some(id.to_string()),
            facet_id: None,
            candidate: candidate.filter(|c| !c.is_empty()),
            source_refs: source_refs.unwrap_or_default(),
            reason: reason.filter(|r| !r.is_empty()),
            limits: limits.filter(|l| !l.is_empty()),
        };
        evidence.facet_interpretations.push(entry.clone());
        entry
    };

    evidence.save_to_path(evidence_path)?;
    Ok(updated)
}

/// Extract evidence IDs cited in markdown (e.g. `docs/authoring/characters.md`).
#[must_use]
pub fn extract_markdown_evidence_citations(markdown: &str) -> BTreeSet<String> {
    let mut citations = BTreeSet::new();

    let triggers = [
        "来源见",
        "来源证据见",
        "来源与推断边界见",
        "来源证据的",
        "来源见证据文件中的",
        "依据见",
        "复用已收录的",
        "复用",
        "见证据文件中的",
        "见来源证据的",
        "见来源证据中的",
        "来源 `",
        "来源: `",
        "见 `",
        "依据 `",
    ];

    for line in markdown.lines() {
        let mut byte_offset = 0;
        let mut last_was_citation = false;
        let mut last_end = 0;

        while let Some(tick_open) = line[byte_offset..].find('`') {
            let abs_open = byte_offset + tick_open;
            if let Some(tick_close) = line[abs_open + 1..].find('`') {
                let abs_close = abs_open + 1 + tick_close;
                let token = &line[abs_open + 1..abs_close];

                let before = &line[..abs_open];
                let between = &line[last_end..abs_open];
                let preceding_chars: String = before
                    .chars()
                    .rev()
                    .take(35)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();

                let is_parenthesized = (before.trim_end().ends_with('（')
                    || before.trim_end().ends_with('('))
                    && (line[abs_close + 1..].trim_start().starts_with('）')
                        || line[abs_close + 1..].trim_start().starts_with(')'))
                    && token.contains(':');

                let has_trigger = triggers.iter().any(|&t| preceding_chars.contains(t));
                let between_trimmed = between.trim();
                let is_chained =
                    last_was_citation && matches!(between_trimmed, "与" | "和" | "、" | "," | "及");

                if (is_parenthesized || has_trigger || is_chained)
                    && !token.starts_with("raw_transcripts/")
                    && !token.starts_with("http")
                    && !token.is_empty()
                {
                    if token.contains(':')
                        || token.starts_with("vanilla_")
                        || token.starts_with("coconut_")
                        || token.starts_with("chocola_")
                        || token.starts_with("azuki_")
                        || token.starts_with("maple_")
                        || token.starts_with("cinnamon_")
                        || token.starts_with("shigure_")
                        || token.starts_with("fraise_")
                        || token.starts_with("shared_")
                    {
                        citations.insert(token.to_string());
                        last_was_citation = true;
                    } else {
                        last_was_citation = false;
                    }
                } else {
                    last_was_citation = false;
                }

                last_end = abs_close + 1;
                byte_offset = abs_close + 1;
            } else {
                break;
            }
        }
    }

    citations
}

#[derive(Debug, Default)]
pub struct CheckReport {
    pub markdown_file_count: usize,
    pub candidate_count: usize,
    pub facet_interpretation_count: usize,
    pub guide_interpretation_count: usize,
    pub source_count: usize,
    pub markdown_citation_count: usize,
    pub tsv_verified_sources: usize,
    pub tsv_skipped: bool,
    pub catalog_checked: bool,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CatalogPaths<'a> {
    pub facets_path: Option<&'a Path>,
    pub characterizations_path: Option<&'a Path>,
    pub groups_path: Option<&'a Path>,
}

fn check_unique_ids(
    evidence: &CharacterizationEvidenceFile,
    report: &mut CheckReport,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut all_evidence_ids = BTreeSet::new();

    // 1. Check duplicate candidate IDs
    let mut candidate_ids = BTreeSet::new();
    for c in &evidence.candidates {
        if !candidate_ids.insert(c.id.clone()) {
            report
                .errors
                .push(format!("duplicate candidate id '{}'", c.id));
        }
        all_evidence_ids.insert(c.id.clone());
    }

    // 2. Check duplicate facet interpretation IDs
    let mut facet_ids = BTreeSet::new();
    for f in &evidence.facet_interpretations {
        let fid = f.entry_id();
        if fid.is_empty() {
            report
                .errors
                .push("facet interpretation missing both 'id' and 'facet_id'".into());
        } else if !facet_ids.insert(fid.to_string()) {
            report
                .errors
                .push(format!("duplicate facet interpretation id '{fid}'"));
        }
        all_evidence_ids.insert(fid.to_string());
    }

    // 3. Check duplicate guide interpretation IDs
    let mut guide_ids = BTreeSet::new();
    for g in &evidence.guide_interpretations {
        if !guide_ids.insert(g.id.clone()) {
            report
                .errors
                .push(format!("duplicate guide interpretation id '{}'", g.id));
        }
        all_evidence_ids.insert(g.id.clone());
    }

    // 4. Check duplicate source IDs
    let mut source_ids = BTreeSet::new();
    for (k, s) in &evidence.sources {
        if k != &s.id {
            report.errors.push(format!(
                "sources key '{k}' does not match source id '{}'",
                s.id
            ));
        }
        if !source_ids.insert(s.id.clone()) {
            report
                .errors
                .push(format!("duplicate source id '{}'", s.id));
        }
        all_evidence_ids.insert(s.id.clone());
    }

    (all_evidence_ids, source_ids)
}

fn check_source_references(
    evidence: &CharacterizationEvidenceFile,
    source_ids: &BTreeSet<String>,
    report: &mut CheckReport,
) {
    for c in &evidence.candidates {
        for r in &c.source_refs {
            if !source_ids.contains(r) {
                report.errors.push(format!(
                    "candidate '{}' references unknown source '{r}'",
                    c.id
                ));
            }
        }
    }
    for f in &evidence.facet_interpretations {
        let fid = f.entry_id();
        for r in &f.source_refs {
            if !source_ids.contains(r) {
                report.errors.push(format!(
                    "facet interpretation '{fid}' references unknown source '{r}'"
                ));
            }
        }
    }
    for g in &evidence.guide_interpretations {
        for r in &g.source_refs {
            if !source_ids.contains(r) {
                report.errors.push(format!(
                    "guide interpretation '{}' references unknown source '{r}'",
                    g.id
                ));
            }
        }
    }
}

fn check_markdown_citations(
    markdown_paths: &[&Path],
    all_evidence_ids: &BTreeSet<String>,
    report: &mut CheckReport,
) -> Result<(), String> {
    for md_path in markdown_paths {
        let md_content = fs::read_to_string(md_path)
            .map_err(|e| format!("failed to read markdown {}: {e}", md_path.display()))?;
        let citations = extract_markdown_evidence_citations(&md_content);
        report.markdown_file_count += 1;
        report.markdown_citation_count += citations.len();
        for cit in citations {
            if !all_evidence_ids.contains(&cit) {
                report.errors.push(format!(
                    "markdown '{}' references unknown evidence ID '{cit}'",
                    md_path.display()
                ));
            }
        }
    }
    Ok(())
}

fn check_transcripts(
    evidence: &CharacterizationEvidenceFile,
    transcripts_dir: Option<&Path>,
    report: &mut CheckReport,
) {
    let Some(base_dir) = transcripts_dir.filter(|d| d.is_dir()) else {
        report.tsv_skipped = true;
        return;
    };

    let mut tsv_cache: BTreeMap<String, (Vec<String>, String, usize, usize)> = BTreeMap::new();

    for s in evidence.sources.values() {
        // Find TSV file
        let tsv_subpath = Path::new(&s.file);
        let resolved_path = if tsv_subpath.is_relative() {
            // If s.file starts with "raw_transcripts/", resolve relative to base_dir parent
            if let Ok(rel) = tsv_subpath.strip_prefix("raw_transcripts") {
                base_dir.join(rel)
            } else {
                base_dir.join(tsv_subpath)
            }
        } else {
            tsv_subpath.to_path_buf()
        };

        if !resolved_path.exists() {
            report.errors.push(format!(
                "source '{}' file '{}' not found at '{}'",
                s.id,
                s.file,
                resolved_path.display()
            ));
            continue;
        }

        let cache_key = resolved_path.to_string_lossy().to_string();
        if !tsv_cache.contains_key(&cache_key) {
            let content = match fs::read_to_string(&resolved_path) {
                Ok(c) => c,
                Err(e) => {
                    report
                        .errors
                        .push(format!("failed to read {}: {e}", resolved_path.display()));
                    continue;
                }
            };
            let lines: Vec<String> = content.lines().map(String::from).collect();
            if lines.is_empty() {
                report
                    .errors
                    .push(format!("TSV {} is empty", resolved_path.display()));
                continue;
            }
            let (spk_col, txt_col) = match detect_tsv_columns(&lines[0]) {
                Ok(cols) => cols,
                Err(e) => {
                    report
                        .errors
                        .push(format!("{}: {e}", resolved_path.display()));
                    continue;
                }
            };
            let hash = match file_sha256(&resolved_path) {
                Ok(h) => h,
                Err(e) => {
                    report.errors.push(e);
                    continue;
                }
            };
            tsv_cache.insert(cache_key.clone(), (lines, hash, spk_col, txt_col));
        }

        let (tsv_lines, expected_hash, spk_col, txt_col) = &tsv_cache[&cache_key];

        // Verify sha256
        if s.transcript_sha256 != *expected_hash {
            report.errors.push(format!(
                "source '{}' transcript_sha256 mismatch: recorded '{}' != actual '{}'",
                s.id, s.transcript_sha256, expected_hash
            ));
        }

        // Verify excerpts line-by-line
        for ex in &s.excerpt {
            if ex.line < 1 || ex.line > tsv_lines.len() {
                report.errors.push(format!(
                    "source '{}' excerpt line {} out of bounds (1..{})",
                    s.id,
                    ex.line,
                    tsv_lines.len()
                ));
                continue;
            }
            let row: Vec<&str> = tsv_lines[ex.line - 1].split('\t').collect();
            let actual_speaker = row.get(*spk_col).copied().unwrap_or("");
            let actual_text = row.get(*txt_col).copied().unwrap_or("");

            if ex.speaker != actual_speaker {
                report.errors.push(format!(
                    "source '{}' line {} speaker mismatch: recorded '{}' != TSV '{}'",
                    s.id, ex.line, ex.speaker, actual_speaker
                ));
            }
            if ex.text != actual_text {
                report.errors.push(format!(
                    "source '{}' line {} text mismatch: recorded '{}' != TSV '{}'",
                    s.id, ex.line, ex.text, actual_text
                ));
            }
        }

        report.tsv_verified_sources += 1;
    }
}

#[derive(Deserialize)]
struct CatalogFacetStub {
    id: String,
}

#[derive(Deserialize)]
struct CatalogCandidateStub {
    id: String,
    actor: String,
    facet_id: String,
    counterpart: String,
}

#[derive(Deserialize)]
struct CatalogGroupStub {
    id: String,
    actor: String,
    counterpart: String,
    candidate_ids: Vec<String>,
}

fn check_catalog_alignment(
    evidence: &CharacterizationEvidenceFile,
    catalogs: CatalogPaths<'_>,
    report: &mut CheckReport,
) -> Result<(), String> {
    let Some(chars_path) = catalogs.characterizations_path.filter(|p| p.exists()) else {
        return Ok(());
    };
    report.catalog_checked = true;

    let raw_chars = fs::read_to_string(chars_path)
        .map_err(|e| format!("failed to read {}: {e}", chars_path.display()))?;
    let candidates: Vec<CatalogCandidateStub> = serde_json::from_str(&raw_chars)
        .map_err(|e| format!("failed to parse {}: {e}", chars_path.display()))?;

    let mut catalog_by_id = BTreeMap::new();
    for c in &candidates {
        if catalog_by_id.insert(c.id.clone(), c).is_some() {
            report.errors.push(format!(
                "duplicate candidate id '{}' in {}",
                c.id,
                chars_path.display()
            ));
        }
    }

    if let Some(facets_path) = catalogs.facets_path.filter(|p| p.exists()) {
        let raw_facets = fs::read_to_string(facets_path)
            .map_err(|e| format!("failed to read {}: {e}", facets_path.display()))?;
        let facets: Vec<CatalogFacetStub> = serde_json::from_str(&raw_facets)
            .map_err(|e| format!("failed to parse {}: {e}", facets_path.display()))?;
        let facet_ids: BTreeSet<&str> = facets.iter().map(|f| f.id.as_str()).collect();
        for c in &candidates {
            if !facet_ids.contains(c.facet_id.as_str()) {
                report.errors.push(format!(
                    "candidate '{}' in {} references unknown facet_id '{}'",
                    c.id,
                    chars_path.display(),
                    c.facet_id
                ));
            }
        }
    }

    if let Some(groups_path) = catalogs.groups_path.filter(|p| p.exists()) {
        let raw_groups = fs::read_to_string(groups_path)
            .map_err(|e| format!("failed to read {}: {e}", groups_path.display()))?;
        let groups: Vec<CatalogGroupStub> = serde_json::from_str(&raw_groups)
            .map_err(|e| format!("failed to parse {}: {e}", groups_path.display()))?;
        for g in &groups {
            for cid in &g.candidate_ids {
                if let Some(cand) = catalog_by_id.get(cid) {
                    if cand.actor != g.actor || cand.counterpart != g.counterpart {
                        report.errors.push(format!(
                            "relationship group '{}' ({} -> {}) references candidate '{}' with mismatched pair ({} -> {})",
                            g.id, g.actor, g.counterpart, cid, cand.actor, cand.counterpart
                        ));
                    }
                } else {
                    report.errors.push(format!(
                        "relationship group '{}' in {} references unknown candidate_id '{}'",
                        g.id,
                        groups_path.display(),
                        cid
                    ));
                }
            }
        }
    }

    let catalog_ids: BTreeSet<String> = catalog_by_id.into_keys().collect();
    let evidence_ids: BTreeSet<String> = evidence.candidates.iter().map(|c| c.id.clone()).collect();
    for missing in catalog_ids.difference(&evidence_ids) {
        report.errors.push(format!(
            "candidate '{missing}' exists in {} but is missing in characterization-evidence.json",
            chars_path.display()
        ));
    }
    for extra in evidence_ids.difference(&catalog_ids) {
        report.errors.push(format!(
            "candidate '{extra}' exists in characterization-evidence.json but is missing in {}",
            chars_path.display()
        ));
    }

    Ok(())
}

/// Maintained citation inputs checked by the repository and the CLI together.
pub const EVIDENCE_MARKDOWN_PATHS: &[&str] = &[
    "docs/authoring/characters.md",
    "docs/authoring/character-evidence.md",
    "docs/reference/character-policy-adoption-notes.md",
];

/// Comprehensive verification of characterization evidence structure, citations, optional local TSV alignment, and optional production catalogs.
pub fn check_evidence_with_catalogs(
    evidence_path: &Path,
    markdown_paths: &[&Path],
    transcripts_dir: Option<&Path>,
    catalogs: CatalogPaths<'_>,
) -> Result<CheckReport, String> {
    let mut report = CheckReport::default();
    let evidence = CharacterizationEvidenceFile::load_from_path(evidence_path)?;

    report.candidate_count = evidence.candidates.len();
    report.facet_interpretation_count = evidence.facet_interpretations.len();
    report.guide_interpretation_count = evidence.guide_interpretations.len();
    report.source_count = evidence.sources.len();

    let (all_evidence_ids, source_ids) = check_unique_ids(&evidence, &mut report);
    check_source_references(&evidence, &source_ids, &mut report);
    check_markdown_citations(markdown_paths, &all_evidence_ids, &mut report)?;
    check_transcripts(&evidence, transcripts_dir, &mut report);
    check_catalog_alignment(&evidence, catalogs, &mut report)?;

    Ok(report)
}

/// Comprehensive verification of characterization evidence structure, citations, and optional local TSV alignment.
pub fn check_evidence(
    evidence_path: &Path,
    markdown_paths: &[&Path],
    transcripts_dir: Option<&Path>,
) -> Result<CheckReport, String> {
    check_evidence_with_catalogs(
        evidence_path,
        markdown_paths,
        transcripts_dir,
        CatalogPaths::default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn citation_batch_checks_later_documents_and_rejects_missing_inputs() {
        let dir = tempdir().unwrap();
        let first = dir.path().join("first.md");
        let second = dir.path().join("second.md");
        fs::write(&first, "来源见 `vanilla:known`。").unwrap();
        fs::write(&second, "来源见 `vanilla:unknown`。").unwrap();
        let known = BTreeSet::from(["vanilla:known".to_owned()]);
        let mut report = CheckReport::default();
        check_markdown_citations(&[&first, &second], &known, &mut report).unwrap();
        assert_eq!(report.markdown_file_count, 2);
        assert_eq!(report.markdown_citation_count, 2);
        assert_eq!(report.errors.len(), 1);
        assert!(report.errors[0].contains("second.md"));
        assert!(report.errors[0].contains("vanilla:unknown"));

        fs::remove_file(&second).unwrap();
        let error =
            check_markdown_citations(&[&first, &second], &known, &mut CheckReport::default())
                .unwrap_err();
        assert!(error.contains("second.md"));
    }

    #[test]
    fn test_parse_lines_spec_valid_and_invalid() {
        assert_eq!(parse_lines_spec("150").unwrap(), vec![150]);
        assert_eq!(
            parse_lines_spec("150-153").unwrap(),
            vec![150, 151, 152, 153]
        );
        assert_eq!(parse_lines_spec("150..152").unwrap(), vec![150, 151, 152]);
        assert_eq!(
            parse_lines_spec("150, 152, 155").unwrap(),
            vec![150, 152, 155]
        );
        assert_eq!(
            parse_lines_spec("10-12, 15..16, 20").unwrap(),
            vec![10, 11, 12, 15, 16, 20]
        );

        assert!(parse_lines_spec("").is_err());
        assert!(parse_lines_spec("15-10").is_err());
        assert!(parse_lines_spec("abc").is_err());
    }

    #[test]
    fn test_detect_tsv_columns() {
        let with_voice = "Name\tVoice\tDialogue\tH\tEmotion\tAction\n";
        assert_eq!(detect_tsv_columns(with_voice).unwrap(), (0, 2));

        let without_voice = "Name\tDialogue\tH\tEmotion\tAction\n";
        assert_eq!(detect_tsv_columns(without_voice).unwrap(), (0, 1));

        let missing = "Name\tVoice\tH\n";
        assert!(detect_tsv_columns(missing).is_err());
    }

    #[test]
    fn test_extract_tsv_excerpt_and_upsert_source() {
        let dir = tempdir().unwrap();
        let tsv_path = dir.path().join("sample.tsv");
        let tsv_content = "Name\tVoice\tDialogue\tH\tEmotion\tAction\n\
                           巧克力\tsyo_001\t今天天气真好喵！\t0.0\t开心\t微笑\n\
                           香草\tvani_001\t确实是适合小憩的天气。\t0.0\t平静\t点头\n";
        fs::write(&tsv_path, tsv_content).unwrap();

        let (excerpt, hash) = extract_tsv_excerpt(&tsv_path, &[2, 3]).unwrap();
        assert_eq!(excerpt.len(), 2);
        assert_eq!(excerpt[0].line, 2);
        assert_eq!(excerpt[0].speaker, "巧克力");
        assert_eq!(excerpt[0].text, "今天天气真好喵！");
        assert_eq!(excerpt[1].line, 3);
        assert_eq!(excerpt[1].speaker, "香草");
        assert_eq!(excerpt[1].text, "确实是适合小憩的天气。");
        assert_eq!(hash, file_sha256(&tsv_path).unwrap());

        let evidence_path = dir.path().join("evidence.json");
        let empty_catalog = CharacterizationEvidenceFile {
            schema_version: 1,
            purpose: "test".into(),
            limits: vec![],
            candidates: vec![],
            facet_interpretations: vec![],
            sources: BTreeMap::new(),
            guide_interpretations: vec![],
        };
        empty_catalog.save_to_path(&evidence_path).unwrap();

        let upserted = upsert_source(
            &evidence_path,
            "test:sample_source",
            &tsv_path,
            "2-3",
            "测试摘录",
        )
        .unwrap();

        assert_eq!(upserted.id, "test:sample_source");
        assert_eq!(upserted.start_line, 2);
        assert_eq!(upserted.end_line, 3);
        assert_eq!(upserted.topic.as_deref(), Some("测试摘录"));

        let reloaded = CharacterizationEvidenceFile::load_from_path(&evidence_path).unwrap();
        assert!(reloaded.sources.contains_key("test:sample_source"));
    }

    #[test]
    fn test_extract_markdown_citations() {
        let md = "来源证据见 `vanilla:V1P039`，复用 `azuki:V3_dress_affection`。\n\
                  双子亲吻复核来源见 `vanilla_chocola:V4_romantic_affection`。\n\
                  打扫自夸片段（`four_facets:H05`）。\n\
                  独立音乐 facet 来源见 `cinnamon:V3S005` 与 `cinnamon_5`。\n\
                  草莓侧面来源见 `fraise_closeness`。\n\
                  此处 `raw_transcripts/v15538_zh_no_h.tsv:100` 应被跳过。\n";

        let citations = extract_markdown_evidence_citations(md);
        assert!(citations.contains("vanilla:V1P039"));
        assert!(citations.contains("azuki:V3_dress_affection"));
        assert!(citations.contains("vanilla_chocola:V4_romantic_affection"));
        assert!(citations.contains("four_facets:H05"));
        assert!(citations.contains("cinnamon:V3S005"));
        assert!(citations.contains("cinnamon_5"));
        assert!(citations.contains("fraise_closeness"));
        assert!(!citations.iter().any(|c| c.contains("raw_transcripts")));
    }

    #[test]
    fn test_check_evidence_detects_duplicate_and_dangling() {
        let dir = tempdir().unwrap();
        let evidence_path = dir.path().join("invalid_evidence.json");

        let bad_catalog = CharacterizationEvidenceFile {
            schema_version: 1,
            purpose: "test".into(),
            limits: vec![],
            candidates: vec![
                CandidateEvidence {
                    id: "test:dup".into(),
                    source_refs: vec!["missing:source".into()],
                    source_assessment_scope: None,
                    portability: None,
                },
                CandidateEvidence {
                    id: "test:dup".into(),
                    source_refs: vec![],
                    source_assessment_scope: None,
                    portability: None,
                },
            ],
            facet_interpretations: vec![],
            sources: BTreeMap::new(),
            guide_interpretations: vec![],
        };
        bad_catalog.save_to_path(&evidence_path).unwrap();

        let report = check_evidence(&evidence_path, &[], None).unwrap();
        assert!(
            report
                .errors
                .iter()
                .any(|e| e.contains("duplicate candidate id 'test:dup'"))
        );
        assert!(
            report
                .errors
                .iter()
                .any(|e| e.contains("references unknown source 'missing:source'"))
        );
    }

    #[test]
    fn test_upsert_remove_candidate_and_facet_interpretation() {
        let dir = tempdir().unwrap();
        let evidence_path = dir.path().join("evidence.json");
        let make_src = |id: &str| SourceExcerpt {
            id: id.into(),
            file: "raw_transcripts/sample.tsv".into(),
            start_line: 2,
            end_line: 2,
            topic: None,
            excerpt: vec![],
            transcript_sha256: "abc".into(),
        };
        let mut sources = BTreeMap::new();
        sources.insert("s:shared".into(), make_src("s:shared"));
        sources.insert("s:exclusive".into(), make_src("s:exclusive"));
        sources.insert(
            "s:historical_unreferenced".into(),
            make_src("s:historical_unreferenced"),
        );

        let catalog = CharacterizationEvidenceFile {
            schema_version: 1,
            purpose: "test".into(),
            limits: vec![],
            candidates: vec![],
            facet_interpretations: vec![],
            sources,
            guide_interpretations: vec![],
        };
        catalog.save_to_path(&evidence_path).unwrap();

        assert!(
            upsert_candidate(
                &evidence_path,
                "chocola_kashou:test_one",
                Some(vec!["s:unknown".into()]),
                None,
                None,
            )
            .is_err()
        );

        let inserted = upsert_candidate(
            &evidence_path,
            "chocola_kashou:test_one",
            Some(vec!["s:shared".into(), "s:exclusive".into()]),
            Some("initial portability".into()),
            Some("initial scope".into()),
        )
        .unwrap();
        assert_eq!(inserted.source_refs.len(), 2);

        let updated = upsert_candidate(
            &evidence_path,
            "chocola_kashou:test_one",
            None,
            Some("updated portability".into()),
            None,
        )
        .unwrap();
        assert_eq!(updated.portability.as_deref(), Some("updated portability"));
        assert_eq!(
            updated.source_assessment_scope.as_deref(),
            Some("initial scope")
        );
        assert_eq!(updated.source_refs, vec!["s:shared", "s:exclusive"]);

        let facet = upsert_facet_interpretation(
            &evidence_path,
            "chocola_3",
            None,
            Some(vec!["s:shared".into()]),
            Some("facet reason".into()),
            Some(vec!["limit 1".into()]),
        )
        .unwrap();
        assert_eq!(facet.entry_id(), "chocola_3");

        let removed =
            remove_candidates(&evidence_path, &["chocola_kashou:test_one".into()], true).unwrap();
        assert_eq!(removed.removed_candidates, vec!["chocola_kashou:test_one"]);
        // Only s:exclusive becomes orphaned from this removal; s:shared is still used by chocola_3,
        // and s:historical_unreferenced was not owned by the removed candidate.
        assert_eq!(removed.pruned_sources, vec!["s:exclusive"]);

        let reloaded = CharacterizationEvidenceFile::load_from_path(&evidence_path).unwrap();
        assert!(reloaded.candidates.is_empty());
        assert!(reloaded.sources.contains_key("s:shared"));
        assert!(reloaded.sources.contains_key("s:historical_unreferenced"));
        assert!(!reloaded.sources.contains_key("s:exclusive"));
    }
}
