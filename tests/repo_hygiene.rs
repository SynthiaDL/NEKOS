//! Deterministic offline repository hygiene checks complementing `tests/architecture.rs`.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use nekos::{
    components::{
        expression_tasks::config::RuleSet,
        planning::{
            characterization::Candidate, config::file::PlanningConfigFile, relationship::Group,
            state::PlanningState,
        },
        review::config::file::ReviewConfigFile,
        scenes::SceneFile,
        writing::config::file::WritingConfigFile,
    },
    config::{RuntimeConfigFile, files as config_files},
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

fn read_toml_version(path: &Path) -> u32 {
    let raw = std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
    let table: toml::Table = toml::from_str(&raw)
        .unwrap_or_else(|error| panic!("failed to parse TOML {}: {error}", path.display()));
    let integer = table
        .get("version")
        .and_then(toml::Value::as_integer)
        .unwrap_or_else(|| panic!("missing integer version in {}", path.display()));
    u32::try_from(integer)
        .unwrap_or_else(|_| panic!("out-of-range version {integer} in {}", path.display()))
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

/// Strip line/block comments; if `blank_literals` is true, also blank string/char literal bodies
/// while preserving code structure, attributes, delimiters, and newlines.
fn strip_rust_source(source: &str, blank_literals: bool) -> String {
    let bytes = source.as_bytes();
    let mut output = String::with_capacity(source.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes[i..].starts_with(b"/*") {
            let mut depth = 1usize;
            i += 2;
            while i < bytes.len() && depth > 0 {
                if bytes[i..].starts_with(b"/*") {
                    depth += 1;
                    i += 2;
                } else if bytes[i..].starts_with(b"*/") {
                    depth -= 1;
                    i += 2;
                } else {
                    if bytes[i] == b'\n' {
                        output.push('\n');
                    }
                    let ch = source[i..].chars().next().unwrap();
                    i += ch.len_utf8();
                }
            }
            output.push(' ');
            continue;
        }
        if let Some(after_raw) = try_process_raw_string(source, i, blank_literals, &mut output) {
            i = after_raw;
            continue;
        }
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
                    let ch = source[i..].chars().next().unwrap();
                    i += ch.len_utf8();
                }
            }
            if blank_literals {
                output.push('"');
                for &b in &bytes[start + 1..i.saturating_sub(1)] {
                    if b == b'\n' {
                        output.push('\n');
                    }
                }
                output.push('"');
            } else {
                output.push_str(&source[start..i]);
            }
            continue;
        }
        if let Some(after_char) = try_process_char_literal(source, i, blank_literals, &mut output) {
            i = after_char;
            continue;
        }
        let ch = source[i..].chars().next().unwrap();
        output.push(ch);
        i += ch.len_utf8();
    }
    output
}

fn try_process_raw_string(
    source: &str,
    start: usize,
    blank_literals: bool,
    output: &mut String,
) -> Option<usize> {
    let bytes = source.as_bytes();
    if bytes[start] != b'r' {
        return None;
    }
    if start > 0 {
        let prev = bytes[start - 1];
        let is_prefix = (prev == b'b' || prev == b'c')
            && (start == 1
                || !(bytes[start - 2].is_ascii_alphanumeric() || bytes[start - 2] == b'_'));
        if !is_prefix && (prev.is_ascii_alphanumeric() || prev == b'_') {
            return None;
        }
    }
    let mut cursor = start + 1;
    let mut hashes = 0usize;
    while cursor < bytes.len() && bytes[cursor] == b'#' {
        hashes += 1;
        cursor += 1;
    }
    if cursor >= bytes.len() || bytes[cursor] != b'"' {
        return None;
    }
    let body_start = cursor + 1;
    cursor = body_start;
    let mut end_index = bytes.len();
    while cursor < bytes.len() {
        if bytes[cursor] == b'"'
            && cursor + hashes < bytes.len()
            && bytes[cursor + 1..cursor + 1 + hashes]
                .iter()
                .all(|&b| b == b'#')
        {
            end_index = cursor + 1 + hashes;
            break;
        }
        let ch = source[cursor..].chars().next().unwrap();
        cursor += ch.len_utf8();
    }
    if blank_literals {
        output.push('"');
        for &b in &bytes[body_start..cursor.min(bytes.len())] {
            if b == b'\n' {
                output.push('\n');
            }
        }
        output.push('"');
    } else {
        output.push_str(&source[start..end_index]);
    }
    Some(end_index)
}

fn try_process_char_literal(
    source: &str,
    start: usize,
    blank_literals: bool,
    output: &mut String,
) -> Option<usize> {
    let bytes = source.as_bytes();
    if bytes[start] != b'\'' || start + 2 >= bytes.len() {
        return None;
    }
    if bytes[start + 1] == b'\\' {
        let mut cursor = start + 2;
        while cursor < bytes.len() && bytes[cursor] != b'\n' {
            if bytes[cursor] == b'\'' {
                let end = cursor + 1;
                if blank_literals {
                    output.push_str("''");
                } else {
                    output.push_str(&source[start..end]);
                }
                return Some(end);
            }
            let ch = source[cursor..].chars().next().unwrap();
            cursor += ch.len_utf8();
        }
        return None;
    }
    let first_char = source[start + 1..].chars().next()?;
    if first_char == '\n' || first_char == '\'' {
        return None;
    }
    let close_quote = start + 1 + first_char.len_utf8();
    if close_quote < bytes.len() && bytes[close_quote] == b'\'' {
        let end = close_quote + 1;
        if blank_literals {
            output.push_str("''");
        } else {
            output.push_str(&source[start..end]);
        }
        return Some(end);
    }
    None
}

fn split_top_level_comma_args(input: &str) -> Vec<&str> {
    let bytes = input.as_bytes();
    let mut parts = Vec::new();
    let mut paren_depth = 0usize;
    let mut in_quotes = false;
    let mut piece_start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if in_quotes {
            if bytes[i] == b'\\' {
                i = (i + 2).min(bytes.len());
                continue;
            }
            if bytes[i] == b'"' {
                in_quotes = false;
            }
            i += 1;
            continue;
        }
        match bytes[i] {
            b'"' => in_quotes = true,
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b',' if paren_depth == 0 => {
                let trimmed = input[piece_start..i].trim();
                if !trimmed.is_empty() {
                    parts.push(trimmed);
                }
                piece_start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    let tail = input[piece_start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts
}

/// Returns `true` iff a `cfg(...)` predicate is guaranteed to be enabled ONLY under `cfg(test)`.
fn is_cfg_predicate_test_only(predicate: &str) -> bool {
    let trimmed = predicate.trim();
    if trimmed == "test" {
        return true;
    }
    if let Some(rest) = trimmed.strip_prefix("all") {
        let rest = rest.trim_start();
        if let Some(inner) = rest.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
            let args = split_top_level_comma_args(inner);
            return args.into_iter().any(is_cfg_predicate_test_only);
        }
    }
    if let Some(rest) = trimmed.strip_prefix("any") {
        let rest = rest.trim_start();
        if let Some(inner) = rest.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
            let args = split_top_level_comma_args(inner);
            return !args.is_empty() && args.into_iter().all(is_cfg_predicate_test_only);
        }
    }
    false
}

fn match_cfg_attribute(source: &str, start: usize, inner_attr: bool) -> Option<(usize, bool)> {
    let bytes = source.as_bytes();
    if bytes.get(start).copied()? != b'#' {
        return None;
    }
    let mut i = skip_ascii_whitespace(bytes, start + 1);
    if inner_attr {
        if bytes.get(i).copied()? != b'!' {
            return None;
        }
        i = skip_ascii_whitespace(bytes, i + 1);
    }
    if bytes.get(i).copied()? != b'[' {
        return None;
    }
    let open_bracket = i;
    let mut bracket_depth = 1usize;
    let mut in_quotes = false;
    let mut close_bracket = open_bracket + 1;
    while close_bracket < bytes.len() && bracket_depth > 0 {
        if in_quotes {
            if bytes[close_bracket] == b'\\' {
                close_bracket = (close_bracket + 2).min(bytes.len());
                continue;
            }
            if bytes[close_bracket] == b'"' {
                in_quotes = false;
            }
            close_bracket += 1;
            continue;
        }
        match bytes[close_bracket] {
            b'"' => in_quotes = true,
            b'[' => bracket_depth += 1,
            b']' => {
                bracket_depth -= 1;
                if bracket_depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        close_bracket += 1;
    }
    if bracket_depth != 0 {
        return None;
    }
    let inside = source[open_bracket + 1..close_bracket].trim();
    let is_test = if let Some(after_cfg) = inside.strip_prefix("cfg") {
        let has_ident_cont = after_cfg
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
        if has_ident_cont {
            false
        } else {
            after_cfg
                .trim_start()
                .strip_prefix('(')
                .and_then(|s| s.strip_suffix(')'))
                .is_some_and(is_cfg_predicate_test_only)
        }
    } else {
        false
    };
    Some((close_bracket + 1, is_test))
}

fn match_cfg_test_attribute(source: &str, start: usize) -> Option<usize> {
    match_cfg_attribute(source, start, false)
        .filter(|&(_, is_test)| is_test)
        .map(|(end, _)| end)
}

fn has_inner_cfg_test_attribute(raw_source: &str) -> bool {
    let cleaned = strip_rust_source(raw_source, true);
    let bytes = cleaned.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        i = skip_ascii_whitespace(bytes, i);
        if i >= bytes.len() {
            break;
        }
        if let Some((after, is_test)) = match_cfg_attribute(&cleaned, i, true) {
            if is_test {
                return true;
            }
            i = after;
        } else {
            break;
        }
    }
    false
}

fn skip_ascii_whitespace(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    index
}

fn skip_outer_attribute(source: &str, start: usize) -> Option<usize> {
    match_cfg_attribute(source, start, false).map(|(end, _)| end)
}

fn skip_visibility_and_qualifiers(mut s: &str) -> &str {
    s = s.trim_start();
    if let Some(after_pub) = s.strip_prefix("pub") {
        let next = after_pub.as_bytes().first().copied();
        if next.is_none_or(|b| !(b.is_ascii_alphanumeric() || b == b'_')) {
            let after_pub = after_pub.trim_start();
            if after_pub.starts_with('(') {
                let mut depth = 0usize;
                for (idx, byte) in after_pub.bytes().enumerate() {
                    if byte == b'(' {
                        depth += 1;
                    } else if byte == b')' {
                        depth -= 1;
                        if depth == 0 {
                            s = after_pub[idx + 1..].trim_start();
                            break;
                        }
                    }
                }
            } else {
                s = after_pub;
            }
        }
    }
    loop {
        if let Some(rest) = strip_keyword(s, "default")
            .or_else(|| strip_keyword(s, "async"))
            .or_else(|| strip_keyword(s, "unsafe"))
        {
            s = rest.trim_start();
            continue;
        }
        if let Some(rest) = strip_keyword(s, "const") {
            let trimmed = rest.trim_start();
            if strip_keyword(trimmed, "fn").is_some() || strip_keyword(trimmed, "unsafe").is_some()
            {
                s = trimmed;
                continue;
            }
        }
        if let Some(rest) = strip_keyword(s, "extern") {
            let trimmed = rest.trim_start();
            if let Some(after_abi) = trimmed.strip_prefix("\"\"") {
                s = after_abi.trim_start();
                continue;
            }
        }
        break;
    }
    s
}

fn strip_keyword<'a>(input: &'a str, kw: &str) -> Option<&'a str> {
    let rest = input.strip_prefix(kw)?;
    if rest
        .as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
    {
        return None;
    }
    Some(rest)
}

fn classify_annotated_target(code_from_target: &str) -> (bool, bool) {
    let s = skip_visibility_and_qualifiers(code_from_target);
    let is_use = strip_keyword(s, "use").is_some();
    let is_item = is_use
        || [
            "mod",
            "fn",
            "struct",
            "enum",
            "union",
            "trait",
            "impl",
            "type",
            "const",
            "static",
            "extern",
            "macro_rules",
        ]
        .into_iter()
        .any(|kw| strip_keyword(s, kw).is_some());
    (is_item, is_use)
}

/// Strip items/fields/arms annotated with test-only `#[cfg(...)]` without truncating or
/// swallowing subsequent production items.
fn strip_cfg_test_items(source: &str) -> String {
    let cleaned = strip_rust_source(source, true);
    let bytes = cleaned.as_bytes();
    let mut output = String::with_capacity(cleaned.len());
    let mut i = 0;
    while i < bytes.len() {
        if let Some(mut cursor) = match_cfg_test_attribute(&cleaned, i) {
            loop {
                cursor = skip_ascii_whitespace(bytes, cursor);
                if let Some(after_attr) = skip_outer_attribute(&cleaned, cursor) {
                    cursor = after_attr;
                } else {
                    break;
                }
            }
            cursor = skip_ascii_whitespace(bytes, cursor);
            let (is_item, is_use) = classify_annotated_target(&cleaned[cursor..]);
            let mut paren_depth = 0usize;
            let mut bracket_depth = 0usize;
            let mut angle_depth = 0usize;
            while cursor < bytes.len() {
                let at_top_delims = paren_depth == 0 && bracket_depth == 0;
                match bytes[cursor] {
                    b'(' => {
                        paren_depth += 1;
                        cursor += 1;
                    }
                    b')' => {
                        paren_depth = paren_depth.saturating_sub(1);
                        cursor += 1;
                    }
                    b'[' => {
                        bracket_depth += 1;
                        cursor += 1;
                    }
                    b']' => {
                        bracket_depth = bracket_depth.saturating_sub(1);
                        cursor += 1;
                    }
                    b'<' if !is_item && at_top_delims => {
                        angle_depth += 1;
                        cursor += 1;
                    }
                    b'>' if !is_item && at_top_delims => {
                        angle_depth = angle_depth.saturating_sub(1);
                        cursor += 1;
                    }
                    b'}' if at_top_delims => {
                        break;
                    }
                    b',' if !is_item && at_top_delims && angle_depth == 0 => {
                        cursor += 1;
                        break;
                    }
                    b'{' if at_top_delims => {
                        let mut brace_depth = 1usize;
                        cursor += 1;
                        while cursor < bytes.len() && brace_depth > 0 {
                            if bytes[cursor] == b'{' {
                                brace_depth += 1;
                            } else if bytes[cursor] == b'}' {
                                brace_depth -= 1;
                            }
                            cursor += 1;
                        }
                        if is_use {
                            continue;
                        }
                        if !is_item {
                            let next = skip_ascii_whitespace(bytes, cursor);
                            if bytes.get(next).copied() == Some(b',') {
                                cursor = next + 1;
                            }
                        }
                        break;
                    }
                    b';' if at_top_delims => {
                        cursor += 1;
                        break;
                    }
                    _ => {
                        let ch = cleaned[cursor..].chars().next().unwrap();
                        cursor += ch.len_utf8();
                    }
                }
            }
            i = cursor;
            continue;
        }
        let ch = cleaned[i..].chars().next().unwrap();
        output.push(ch);
        i += ch.len_utf8();
    }
    output
}

fn find_cfg_test_external_module_files(file_path: &Path, raw_source: &str) -> Vec<PathBuf> {
    let uncommented = strip_rust_source(raw_source, false);
    let bytes = uncommented.as_bytes();
    let mut paths = Vec::new();
    let mut i = 0;
    let mut scratch = String::new();
    while i < bytes.len() {
        if let Some(after_raw) = try_process_raw_string(&uncommented, i, true, &mut scratch) {
            scratch.clear();
            i = after_raw;
            continue;
        }
        if bytes[i] == b'"' {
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
            continue;
        }
        if let Some(after_char) = try_process_char_literal(&uncommented, i, true, &mut scratch) {
            scratch.clear();
            i = after_char;
            continue;
        }
        if let Some(mut cursor) = match_cfg_test_attribute(&uncommented, i) {
            let mut explicit_path: Option<String> = None;
            loop {
                cursor = skip_ascii_whitespace(bytes, cursor);
                if let Some(after_attr) = skip_outer_attribute(&uncommented, cursor) {
                    let attr_text = &uncommented[cursor..after_attr];
                    if let Some((_, rhs)) = attr_text.split_once("path")
                        && let Some((_, quoted)) = rhs.split_once('"')
                        && let Some((value, _)) = quoted.split_once('"')
                    {
                        explicit_path = Some(value.to_owned());
                    }
                    cursor = after_attr;
                } else {
                    break;
                }
            }
            cursor = skip_ascii_whitespace(bytes, cursor);
            let rest = skip_visibility_and_qualifiers(&uncommented[cursor..]);
            if let Some(after_mod) = strip_keyword(rest, "mod") {
                let after_mod = after_mod.trim_start();
                let ident_len = after_mod
                    .bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                    .count();
                let mod_name = &after_mod[..ident_len];
                let tail = after_mod[ident_len..].trim_start();
                if !mod_name.is_empty() && tail.starts_with(';') {
                    let parent = file_path.parent().unwrap_or_else(|| Path::new("."));
                    if let Some(rel) = explicit_path {
                        paths.push(parent.join(rel));
                    } else {
                        let module_dir = if matches!(
                            file_path.file_name().and_then(|n| n.to_str()),
                            Some("mod.rs" | "lib.rs" | "main.rs")
                        ) {
                            parent.to_path_buf()
                        } else {
                            parent.join(file_path.file_stem().unwrap())
                        };
                        paths.push(module_dir.join(format!("{mod_name}.rs")));
                        paths.push(module_dir.join(mod_name).join("mod.rs"));
                    }
                }
            }
            i = cursor;
            continue;
        }
        let ch = uncommented[i..].chars().next().unwrap();
        i += ch.len_utf8();
    }
    paths
}

fn is_test_source_rel_path(rel_to_src: &Path) -> bool {
    let stem = rel_to_src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    stem == "tests"
        || stem.ends_with("_tests")
        || rel_to_src
            .components()
            .any(|comp| comp.as_os_str() == "tests")
}

fn non_test_package_sources(package_dir: &Path) -> Vec<(PathBuf, String)> {
    let src_dir = package_dir.join("src");
    let all_files = sorted_files_with_extension(&src_dir, "rs");
    let mut cfg_test_files = BTreeSet::new();
    for path in &all_files {
        let raw = std::fs::read_to_string(path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        for target in find_cfg_test_external_module_files(path, &raw) {
            if let Ok(canon) = target.canonicalize() {
                cfg_test_files.insert(canon);
            }
        }
    }
    let mut prod_sources = Vec::new();
    for path in all_files {
        let rel = path.strip_prefix(&src_dir).unwrap_or(&path);
        let is_external_test_mod = path
            .canonicalize()
            .is_ok_and(|canon| cfg_test_files.contains(&canon));
        if is_test_source_rel_path(rel) || is_external_test_mod {
            continue;
        }
        let raw = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        if has_inner_cfg_test_attribute(&raw) {
            continue;
        }
        prod_sources.push((path, strip_cfg_test_items(&raw)));
    }
    prod_sources
}

#[derive(Debug, PartialEq, Eq)]
enum SimpleToken {
    Ident(String),
    DoubleColon,
    HashBracket,
    BraceOpen,
    BraceClose,
    PathEnd,
    Comma,
    Semi,
    Other,
}

fn tokenize_stripped_rust(code: &str) -> Vec<SimpleToken> {
    let bytes = code.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
        } else if bytes[i..].starts_with(b"::") {
            tokens.push(SimpleToken::DoubleColon);
            i += 2;
        } else if bytes[i] == b'#' {
            let next = skip_ascii_whitespace(bytes, i + 1);
            if bytes.get(next).copied() == Some(b'[') {
                tokens.push(SimpleToken::HashBracket);
                i = next + 1;
            } else {
                tokens.push(SimpleToken::Other);
                i += 1;
            }
        } else if bytes[i] == b'r'
            && bytes.get(i + 1).copied() == Some(b'#')
            && bytes
                .get(i + 2)
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        {
            let start = i + 2;
            let mut end = start + 1;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            tokens.push(SimpleToken::Ident(code[start..end].to_owned()));
            i = end;
        } else if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            let mut end = i + 1;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            tokens.push(SimpleToken::Ident(code[start..end].to_owned()));
            i = end;
        } else {
            let tok = match bytes[i] {
                b'{' => SimpleToken::BraceOpen,
                b'}' => SimpleToken::BraceClose,
                b'>' | b')' | b']' => SimpleToken::PathEnd,
                b',' => SimpleToken::Comma,
                b';' => SimpleToken::Semi,
                _ => SimpleToken::Other,
            };
            tokens.push(tok);
            let ch = code[i..].chars().next().unwrap();
            i += ch.len_utf8();
        }
    }
    tokens
}

fn collect_crate_and_ident_tokens(code: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let tokens = tokenize_stripped_rust(code);
    let mut crate_refs = BTreeSet::new();
    let mut all_idents = BTreeSet::new();
    let mut in_use_tree = false;
    let mut use_brace_is_root_stack: Vec<bool> = Vec::new();
    let mut at_use_branch_root = false;

    for (index, token) in tokens.iter().enumerate() {
        match token {
            SimpleToken::Ident(name) if name == "use" && !in_use_tree => {
                all_idents.insert(name.clone());
                in_use_tree = true;
                use_brace_is_root_stack.clear();
                at_use_branch_root = true;
                continue;
            }
            SimpleToken::BraceOpen if in_use_tree => {
                let branch_is_root = at_use_branch_root;
                use_brace_is_root_stack.push(branch_is_root);
                at_use_branch_root = branch_is_root;
                continue;
            }
            SimpleToken::BraceClose if in_use_tree => {
                use_brace_is_root_stack.pop();
                at_use_branch_root = false;
                continue;
            }
            SimpleToken::Comma if in_use_tree => {
                at_use_branch_root = use_brace_is_root_stack.last().copied().unwrap_or(false);
                continue;
            }
            SimpleToken::Semi if in_use_tree && use_brace_is_root_stack.is_empty() => {
                in_use_tree = false;
                at_use_branch_root = false;
                continue;
            }
            SimpleToken::DoubleColon if in_use_tree && at_use_branch_root => {
                continue;
            }
            _ => {}
        }

        if let SimpleToken::Ident(name) = token {
            all_idents.insert(name.clone());
            let is_path_kw = matches!(name.as_str(), "crate" | "self" | "super" | "Self");
            if in_use_tree {
                if at_use_branch_root && !is_path_kw {
                    crate_refs.insert(name.clone());
                }
                at_use_branch_root = false;
                continue;
            }

            let prev1 = index.checked_sub(1).map(|idx| &tokens[idx]);
            let prev2 = index.checked_sub(2).map(|idx| &tokens[idx]);
            let next = tokens.get(index + 1);

            let is_extern_crate = prev1 == Some(&SimpleToken::Ident("crate".to_owned()))
                && prev2 == Some(&SimpleToken::Ident("extern".to_owned()));
            let is_root_path_prefix = next == Some(&SimpleToken::DoubleColon)
                && !is_path_kw
                && (prev1 != Some(&SimpleToken::DoubleColon)
                    || !matches!(prev2, Some(SimpleToken::Ident(_) | SimpleToken::PathEnd)));

            if is_extern_crate || prev1 == Some(&SimpleToken::HashBracket) || is_root_path_prefix {
                crate_refs.insert(name.clone());
            }
        }
    }

    (crate_refs, all_idents)
}

fn has_serde_default_attribute(stripped_code: &str) -> bool {
    let bytes = stripped_code.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"serde") {
            let prev_is_ident =
                i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let after = i + 5;
            let next_is_ident = bytes
                .get(after)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
            if !prev_is_ident && !next_is_ident {
                let open = skip_ascii_whitespace(bytes, after);
                if bytes.get(open).copied() == Some(b'(') {
                    let mut depth = 1usize;
                    let mut cursor = open + 1;
                    while cursor < bytes.len() && depth > 0 {
                        if bytes[cursor] == b'(' {
                            depth += 1;
                        } else if bytes[cursor] == b')' {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        cursor += 1;
                    }
                    let (_, idents) =
                        collect_crate_and_ident_tokens(&stripped_code[open + 1..cursor]);
                    if idents.contains("default") {
                        return true;
                    }
                    i = cursor + 1;
                    continue;
                }
            }
        }
        let ch = stripped_code[i..].chars().next().unwrap();
        i += ch.len_utf8();
    }
    false
}

#[test]
fn tracked_configs_and_scenes_load_and_validate() {
    let root = repo_root();
    let runtime_path = root.join("runtime.toml");
    let raw_runtime = config_files::read_path(&runtime_path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", runtime_path.display()));
    let runtime_file = RuntimeConfigFile::parse(&raw_runtime)
        .unwrap_or_else(|error| panic!("failed to parse {}: {error}", runtime_path.display()));
    let checked = runtime_file
        .resolve(&runtime_path, |_env_var| {
            Some("offline-hygiene-credential".to_owned())
        })
        .unwrap_or_else(|error| panic!("failed to validate {}: {error}", runtime_path.display()));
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
    for document in [
        "docs/authoring/characters.md",
        "docs/authoring/character-evidence.md",
    ] {
        let markdown_path = root.join(document);
        let report = nekos_tools::evidence::check_evidence(
            &evidence_path,
            Some(&markdown_path),
            transcripts_dir.is_dir().then_some(&transcripts_dir),
        )
        .unwrap_or_else(|e| panic!("failed to run evidence check for {document}: {e}"));

        assert!(
            report.errors.is_empty(),
            "evidence hygiene check failed for {document} with errors:\n{}",
            report.errors.join("\n")
        );
    }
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

#[test]
fn maintained_docs_declare_current_versions() {
    let root = repo_root();
    let runtime_path = root.join("runtime.toml");
    let planning_path = root.join("planning.toml");
    let writing_path = root.join("writing.toml");
    let review_path = root.join("review.toml");
    let ruleset_path = root.join("prompts/review/argon-expression-rules.json");
    let scene_paths = sorted_files_with_extension(&root.join("scenes"), "toml");
    assert!(!scene_paths.is_empty(), "expected tracked scenes/*.toml");

    // Validate each tracked file through its owning production loader so the extracted
    // version numbers are proven to match the code's single accepted version contract.
    RuntimeConfigFile::parse(&config_files::read_path(&runtime_path).unwrap())
        .unwrap()
        .resolve(&runtime_path, |_| Some("offline-hygiene-credential".into()))
        .unwrap();
    PlanningConfigFile::load(&planning_path).unwrap();
    WritingConfigFile::load(&writing_path).unwrap();
    ReviewConfigFile::load(&review_path).unwrap();

    let runtime_version = read_toml_version(&runtime_path);
    let planning_version = read_toml_version(&planning_path);
    let writing_version = read_toml_version(&writing_path);
    let review_version = read_toml_version(&review_path);
    let ruleset: RuleSet =
        serde_json::from_str(&std::fs::read_to_string(&ruleset_path).unwrap()).unwrap();
    ruleset.validate().unwrap();
    let ruleset_version = ruleset.version;
    let scene_versions: BTreeSet<u32> = scene_paths
        .iter()
        .map(|path| *SceneFile::load(path).unwrap().version())
        .collect();
    assert_eq!(
        scene_versions.len(),
        1,
        "all tracked scenes/*.toml must share the current scene version, got {scene_versions:?}"
    );
    let scene_version = *scene_versions.iter().next().unwrap();
    let planning_state_version = PlanningState::VERSION;
    let storage_schema_version = nekos_storage_schema::VERSION;

    let configuration_doc =
        std::fs::read_to_string(root.join("docs/architecture/configuration.md")).unwrap();
    let persistence_doc =
        std::fs::read_to_string(root.join("docs/architecture/persistence.md")).unwrap();
    let architecture_doc =
        std::fs::read_to_string(root.join("docs/architecture/runtime-architecture.md")).unwrap();

    let expected_declarations = [
        (
            "docs/architecture/configuration.md",
            &configuration_doc,
            format!(
                "`runtime.toml` 为 v{runtime_version}，planning 为 v{planning_version}，writing 为 v{writing_version}，review 为 v{review_version}（表达规则集 JSON 为 v{ruleset_version}，场景文件为 v{scene_version}）；世界存档为 v{planning_state_version}"
            ),
        ),
        (
            "docs/architecture/configuration.md",
            &configuration_doc,
            format!("文件态模型配置（`runtime v{runtime_version}`）"),
        ),
        (
            "docs/architecture/configuration.md",
            &configuration_doc,
            format!(
                "当前版本（runtime v{runtime_version}、planning v{planning_version}、writing v{writing_version}、review v{review_version}）"
            ),
        ),
        (
            "docs/architecture/persistence.md",
            &persistence_doc,
            format!("编码与 v{planning_state_version} 加载"),
        ),
        (
            "docs/architecture/persistence.md",
            &persistence_doc,
            format!("规划状态当前写入 v{planning_state_version}"),
        ),
        (
            "docs/architecture/persistence.md",
            &persistence_doc,
            format!(
                "当前 SQLite `user_version` 为 {storage_schema_version}，与规划状态文档 v{planning_state_version} 各自演进"
            ),
        ),
        (
            "docs/architecture/runtime-architecture.md",
            &architecture_doc,
            format!("至 v{planning_state_version} 的迁移由组件加载边界拥有"),
        ),
        (
            "docs/architecture/runtime-architecture.md",
            &architecture_doc,
            format!("规划状态存档为 v{planning_state_version}"),
        ),
        (
            "docs/architecture/runtime-architecture.md",
            &architecture_doc,
            format!("世界版本为 v{planning_state_version}"),
        ),
    ];

    for (doc_name, doc_body, expected_phrase) in expected_declarations {
        assert!(
            doc_body.contains(&expected_phrase),
            "{doc_name} is out of sync with current version constants; expected to find: {expected_phrase:?}"
        );
    }
}

#[test]
fn production_config_sources_forbid_silent_defaults_and_embedded_prompts() {
    let root = repo_root();
    let mut config_files = sorted_files_with_extension(&root.join("src/config"), "rs");
    for extra in [
        "src/orchestrator/config.rs",
        "src/components/review/repetition.rs",
        "src/components/scenes.rs",
    ] {
        let extra_path = root.join(extra);
        if extra_path.exists() {
            config_files.push(extra_path);
        }
    }
    for path in sorted_files_with_extension(&root.join("src/components"), "rs") {
        let rel = path.strip_prefix(root).unwrap_or(&path);
        let in_config_module = path.file_name().and_then(|n| n.to_str()) == Some("config.rs")
            || rel.components().any(|comp| comp.as_os_str() == "config");
        if in_config_module && !is_test_source_rel_path(rel) {
            config_files.push(path);
        }
    }
    config_files.sort();
    config_files.dedup();
    assert!(
        !config_files.is_empty(),
        "expected production config .rs files"
    );

    for path in config_files {
        let raw = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        if has_inner_cfg_test_attribute(&raw) {
            continue;
        }
        let prod = strip_cfg_test_items(&raw);
        let (_, idents) = collect_crate_and_ident_tokens(&prod);

        assert!(
            !has_serde_default_attribute(&prod),
            "{} uses forbidden `#[serde(... default ...)]` in production config code",
            path.display()
        );
        assert!(
            !idents.contains("include_str") && !idents.contains("include_bytes"),
            "{} embeds static prompt/config content via `include_str!` / `include_bytes!`",
            path.display()
        );
        assert!(
            !idents.contains("Default"),
            "{} references `Default` in production config code",
            path.display()
        );
    }
}

fn collect_manifest_dependencies(
    manifest_path: &Path,
    table: &toml::Table,
    declared_deps: &mut BTreeSet<String>,
) {
    for (key, value) in table {
        let actual_pkg = value
            .as_table()
            .and_then(|t| t.get("package"))
            .and_then(toml::Value::as_str)
            .unwrap_or(key.as_str());
        assert!(
            !matches!(actual_pkg, "dotenv" | "dotenvy")
                && !matches!(key.as_str(), "dotenv" | "dotenvy"),
            "{} declares forbidden `.env` loader `{key}` (`{actual_pkg}`) in runtime dependencies",
            manifest_path.display()
        );
        declared_deps.insert(key.clone());
    }
}

#[test]
fn workspace_runtime_dependencies_are_used_and_never_autoload_dotenv() {
    let root = repo_root();
    let packages = [".", "tools", "storage-schema", "storage-migrate"];

    for package in packages {
        let package_dir = root.join(package);
        let manifest_path = package_dir.join("Cargo.toml");
        let manifest_raw = std::fs::read_to_string(&manifest_path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", manifest_path.display()));
        let manifest: toml::Table = toml::from_str(&manifest_raw)
            .unwrap_or_else(|error| panic!("failed to parse {}: {error}", manifest_path.display()));

        let mut declared_deps = BTreeSet::new();
        if let Some(deps) = manifest.get("dependencies").and_then(toml::Value::as_table) {
            collect_manifest_dependencies(&manifest_path, deps, &mut declared_deps);
        }
        if let Some(targets) = manifest.get("target").and_then(toml::Value::as_table) {
            for target_cfg in targets.values().filter_map(toml::Value::as_table) {
                if let Some(deps) = target_cfg
                    .get("dependencies")
                    .and_then(toml::Value::as_table)
                {
                    collect_manifest_dependencies(&manifest_path, deps, &mut declared_deps);
                }
            }
        }

        let sources = non_test_package_sources(&package_dir);
        assert!(
            !sources.is_empty(),
            "expected non-test src/**/*.rs files in {}",
            package_dir.display()
        );

        let mut referenced_crates = BTreeSet::new();
        for (path, stripped_code) in &sources {
            let (crate_refs, idents) = collect_crate_and_ident_tokens(stripped_code);
            for forbidden in ["dotenv", "dotenvy"] {
                assert!(
                    !idents.contains(forbidden),
                    "{} references `{forbidden}` in non-test runtime code; `.env` must never be autoloaded",
                    path.display()
                );
            }
            referenced_crates.extend(crate_refs);
        }

        for dep_key in declared_deps {
            let crate_ident = dep_key.replace('-', "_");
            assert!(
                referenced_crates.contains(&crate_ident),
                "unused runtime dependency `{dep_key}` (crate `{crate_ident}`) in {}; move test-only crates to [dev-dependencies] or remove it",
                manifest_path.display()
            );
        }
    }
}

#[cfg(test)]
mod helper_tests {
    use std::path::Path;

    use super::{
        collect_crate_and_ident_tokens, extract_markdown_links,
        find_cfg_test_external_module_files, has_inner_cfg_test_attribute,
        has_serde_default_attribute, is_canonical_candidate_id, normalize_relative_markdown_target,
        strip_cfg_test_items,
    };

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
    fn cfg_test_stripper_handles_fields_arrays_compound_cfg_and_preserves_trailing_items() {
        let sample = r##"
            #[cfg(test)]
            use std::collections::{BTreeMap, BTreeSet};

            const QUOTE_CHAR: char = '"';
            const RAW: &str = r#"#[serde(default)] include_str!("x") Default"#;
            const PLAIN_RAW: &str = r"Default";
            /* nested /* #[serde(default)] */ comment */
            // line comment with Default and dotenvy

            pub struct WithTestField {
                pub prod_a: String,
                #[cfg(test)]
                pub test_only: Option<(usize, Vec<u8>)>,
                pub prod_b: usize,
            }

            pub struct TrailingFieldOnly {
                #[cfg(test)]
                pub last_test_field: usize
            }

            #[cfg(all(test, unix))]
            fn fixture_array() -> [u8; 4] {
                #[derive(Default)]
                struct Helper {
                    brace: char,
                }
                [0; 4]
            }

            #[cfg(any(test, debug_assertions))]
            #[derive(Clone, serde::Deserialize)]
            #[serde(deny_unknown_fields, default)]
            pub struct LeakyConfig {
                pub value: String,
            }
        "##;
        let prod = strip_cfg_test_items(sample);
        let (_, idents) = collect_crate_and_ident_tokens(&prod);
        assert!(!idents.contains("Default"));
        assert!(!idents.contains("include_str"));
        assert!(!idents.contains("dotenvy"));
        assert!(!idents.contains("BTreeSet"));
        assert!(idents.contains("prod_b"));
        assert!(idents.contains("LeakyConfig"));
        assert!(has_serde_default_attribute(&prod));
    }

    #[test]
    fn external_cfg_test_module_detector_ignores_comments_and_handles_compound_vis() {
        let sample = r##"
            // #[cfg(test)] mod real_prod_client;
            const DOC: &str = "#[cfg(test)] mod another_prod_mod;";

            #[cfg(all(test, unix))]
            // comment between cfg and mod
            pub(super) mod unix_only_tests;

            #[cfg(test)]
            #[path = "custom/ext_tests.rs"]
            mod custom;
        "##;
        let found = find_cfg_test_external_module_files(Path::new("src/foo/mod.rs"), sample);
        assert!(
            !found.iter().any(|p| p.ends_with("real_prod_client.rs")),
            "commented-out cfg(test) mod must not mark production module as test-only"
        );
        assert!(
            !found.iter().any(|p| p.ends_with("another_prod_mod.rs")),
            "string literal cfg(test) mod must not mark production module as test-only"
        );
        assert!(found.contains(&Path::new("src/foo/unix_only_tests.rs").to_path_buf()));
        assert!(found.contains(&Path::new("src/foo/custom/ext_tests.rs").to_path_buf()));
        assert!(has_inner_cfg_test_attribute(
            "// header\n#![cfg(all(test, unix))]\npub fn helper() {}"
        ));
        assert!(!has_inner_cfg_test_attribute(
            "#![cfg(any(test, unix))]\npub fn prod_on_unix() {}"
        ));
    }

    #[test]
    fn markdown_link_extractor_handles_inline_code_fences_titles_and_ref_defs() {
        let md = "\
```triple-backtick inline code``` at line start does NOT open an unclosed fence!
See [`tools/`](../tools/README.md) and `[ignored](missing.md)`.
Also check [titled](docs/architecture/configuration.md \"Config (v6\") and [angle](<scenes/README.md#top>).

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
                "docs/architecture/configuration.md",
                "scenes/README.md",
                "docs/README.md",
                "storage-migrate/README.md",
            ]
        );
    }

    #[test]
    fn crate_token_collector_distinguishes_crate_paths_from_grouped_submodule_imports() {
        let sample = strip_cfg_test_items(
            r#"
            pub use {anyhow, rusqlite};
            use crate::{error, jsonschema, time};
            use crate::components::{planning::PlanningTask, rand::Seed};
            use super::{tokio:: LocalTokio};
            #[serde(deny_unknown_fields)]
            struct Record {
                time: u64,
                rand: u32,
            }
            fn call() {
                let _ = shlex::split("a b");
                let _ = ::uuid::Uuid::nil();
                let _ = <Record as Trait>::futures::poll();
            }
            "#,
        );
        let (crates, idents) = collect_crate_and_ident_tokens(&sample);
        assert!(crates.contains("anyhow"));
        assert!(crates.contains("rusqlite"));
        assert!(crates.contains("serde"));
        assert!(crates.contains("shlex"));
        assert!(crates.contains("uuid"));
        for not_a_root_crate in ["jsonschema", "time", "planning", "rand", "tokio", "futures"] {
            assert!(
                !crates.contains(not_a_root_crate),
                "internal submodule/field `{not_a_root_crate}` must not count as root crate `{not_a_root_crate}`"
            );
        }
        assert!(idents.contains("time"));
        assert!(idents.contains("rand"));
    }
}
