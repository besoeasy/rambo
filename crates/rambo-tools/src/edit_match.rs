//! Robust text matching for the `edit` tool, modeled after OpenCode's
//! edit strategy: exact match, typographic normalization, then
//! trailing-whitespace-insensitive line matching, while preserving BOM
//! and CRLF/LF line endings.

use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditError {
    Identical,
    EmptyOld,
    NotFound(Option<String>),
    Ambiguous(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditOutcome {
    pub updated: String,
    pub replacements: usize,
}

pub fn apply_edit(
    source: &str,
    old: &str,
    new: &str,
    replace_all: bool,
) -> Result<EditOutcome, EditError> {
    if old.is_empty() {
        return Err(EditError::EmptyOld);
    }
    if old == new {
        return Err(EditError::Identical);
    }
    let (bom, body) = match source.strip_prefix('\u{feff}') {
        Some(rest) => ("\u{feff}", rest),
        None => ("", source),
    };
    let old = old.strip_prefix('\u{feff}').unwrap_or(old);
    let new = new.strip_prefix('\u{feff}').unwrap_or(new);

    let (view, vmap) = lf_view(body);
    let search = old.replace("\r\n", "\n");
    let replacement = new.replace("\r\n", "\n");

    let mut matches = find_occurrences(&view, &search);
    if matches.is_empty() {
        let (norm_view, nmap) = normalize_with_map(&view);
        let norm_search = normalize_text(&search);
        matches = if norm_search.is_empty() {
            Vec::new()
        } else {
            find_occurrences(&norm_view, &norm_search)
                .into_iter()
                .map(|(s, e)| {
                    (
                        *nmap.get(s).unwrap_or(&0),
                        *nmap.get(e).unwrap_or(&view.len()),
                    )
                })
                .collect()
        };
    }
    if matches.is_empty() {
        matches = find_line_occurrences(&view, &search);
    }
    if matches.is_empty() {
        return Err(EditError::NotFound(miss_hint(&view, &search, &replacement)));
    }
    let count = matches.len();
    if count > 1 && !replace_all {
        return Err(EditError::Ambiguous(count));
    }

    let selected: Vec<(usize, usize)> = if replace_all {
        matches
    } else {
        vec![matches[0]]
    };
    let fallback_ending = file_ending(body);
    let mut out = String::with_capacity(body.len() + replacement.len());
    let mut last_src = 0usize;
    for (vs, ve) in selected {
        let ss = *vmap.get(vs).unwrap_or(&0);
        let se = *vmap.get(ve).unwrap_or(&body.len());
        if ss < last_src || se < ss || se > body.len() {
            continue;
        }
        out.push_str(&body[last_src..ss]);
        let region = &body[ss..se];
        let rep = replacement_with_endings(region, &replacement, fallback_ending);
        out.push_str(&rep);
        last_src = se;
    }
    out.push_str(&body[last_src..]);
    Ok(EditOutcome {
        updated: format!("{bom}{out}"),
        replacements: count,
    })
}

fn find_occurrences(haystack: &str, needle: &str) -> Vec<(usize, usize)> {
    if needle.is_empty() {
        return Vec::new();
    }
    haystack
        .match_indices(needle)
        .map(|(s, m)| (s, s + m.len()))
        .collect()
}

/// Source bytes -> LF view (CRLF becomes LF) with a byte-boundary map back.
fn lf_view(source: &str) -> (String, Vec<usize>) {
    let bytes = source.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut map = Vec::with_capacity(bytes.len() + 1);
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
            map.push(i);
            out.push(b'\n');
            i += 2;
        } else {
            map.push(i);
            out.push(bytes[i]);
            i += 1;
        }
    }
    map.push(bytes.len());
    let view = String::from_utf8(out).unwrap_or_else(|_| source.to_string());
    (view, map)
}

fn norm_char(c: char) -> char {
    match c {
        '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => '\'',
        '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' => '"',
        '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2015}'
        | '\u{2212}' => '-',
        '\u{00A0}' | '\u{2002}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => ' ',
        _ => c,
    }
}

fn normalize_text(s: &str) -> String {
    s.chars().map(norm_char).collect()
}

fn normalize_with_map(s: &str) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(s.len());
    let mut map = Vec::with_capacity(s.len() + 1);
    map.push(0);
    for (idx, c) in s.char_indices() {
        let orig_end = idx + c.len_utf8();
        let nc = norm_char(c);
        out.push(nc);
        for _ in 0..nc.len_utf8() {
            map.push(orig_end);
        }
    }
    (out, map)
}

fn find_line_occurrences(view: &str, search: &str) -> Vec<(usize, usize)> {
    let trailing_newline = search.ends_with('\n');
    let mut expected: Vec<&str> = search.split('\n').collect();
    if trailing_newline {
        expected.pop();
    }
    if expected.is_empty() {
        return Vec::new();
    }
    let lines = view_lines(view);
    let wanted: Vec<String> = expected
        .iter()
        .map(|l| normalize_text(l.trim_end()))
        .collect();
    let mut result: Vec<(usize, usize)> = Vec::new();
    for i in 0..lines.len() {
        if i + wanted.len() > lines.len() {
            break;
        }
        let mut ok = true;
        for (j, want) in wanted.iter().enumerate() {
            let (s, _, ce, _) = lines[i + j];
            if normalize_text(view[s..ce].trim_end()) != *want {
                ok = false;
                break;
            }
        }
        if !ok {
            continue;
        }
        let last = lines[i + wanted.len() - 1];
        if trailing_newline && !last.3 {
            continue;
        }
        let start = lines[i].0;
        let end = if trailing_newline { last.1 } else { last.2 };
        if let Some(prev) = result.last() {
            if prev.1 > start {
                continue;
            }
        }
        result.push((start, end));
    }
    result
}

/// (start, end incl. newline, content_end excl. newline, has_newline)
fn view_lines(view: &str) -> Vec<(usize, usize, usize, bool)> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    while start < view.len() {
        if let Some(pos) = view[start..].find('\n') {
            let nl = start + pos;
            lines.push((start, nl + 1, nl, true));
            start = nl + 1;
        } else {
            lines.push((start, view.len(), view.len(), false));
            break;
        }
    }
    lines
}

fn has_bare_lf(s: &str) -> bool {
    let b = s.as_bytes();
    for (i, c) in b.iter().enumerate() {
        if *c == b'\n' && (i == 0 || b[i - 1] != b'\r') {
            return true;
        }
    }
    false
}

fn file_ending(s: &str) -> &'static str {
    let crlf = s.matches("\r\n").count();
    let total_lf = s.matches('\n').count();
    let lf = total_lf.saturating_sub(crlf);
    if crlf > lf { "\r\n" } else { "\n" }
}

fn replacement_with_endings(region: &str, replacement: &str, fallback: &str) -> String {
    if !replacement.contains('\n') {
        return replacement.to_string();
    }
    let ending = if region.contains("\r\n") && !has_bare_lf(region) {
        "\r\n"
    } else if region.contains('\n') && !region.contains("\r\n") {
        "\n"
    } else if region.contains('\n') {
        let crlf = region.matches("\r\n").count();
        let lf = region.matches('\n').count().saturating_sub(crlf);
        if crlf > lf { "\r\n" } else { "\n" }
    } else {
        fallback
    };
    if ending == "\n" {
        replacement.to_string()
    } else {
        replacement.replace('\n', ending)
    }
}

/// Short diagnosis for a missed edit so the next attempt can succeed
/// without rereading the file.
pub fn miss_hint(source: &str, old: &str, new: &str) -> Option<String> {
    let view = source.replace("\r\n", "\n");
    let replacement = new.replace("\r\n", "\n");
    if replacement.trim().chars().count() >= 20
        && normalize_text(&view).contains(&normalize_text(&replacement))
    {
        return Some("newString is already in the file, so this edit may already be applied.".into());
    }
    let key = |line: &str| -> String {
        normalize_text(line).split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let distinct = |line: &str| line.chars().any(|c| c.is_alphanumeric());
    let lines: Vec<&str> = view.split('\n').collect();
    let search_owned: Vec<String> = old
        .replace("\r\n", "\n")
        .split('\n')
        .map(|s| s.to_string())
        .collect();
    let mut positions: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, line) in lines.iter().enumerate() {
        let value = key(line);
        if distinct(&value) {
            positions.entry(value).or_default().push(index);
        }
    }
    let mut votes: HashMap<isize, usize> = HashMap::new();
    let mut wanted = 0usize;
    for (offset, line) in search_owned.iter().enumerate() {
        let value = key(line);
        if !distinct(&value) {
            continue;
        }
        wanted += 1;
        if let Some(found) = positions.get(&value) {
            for index in found {
                let start = *index as isize - offset as isize;
                *votes.entry(start).or_default() += 1;
            }
        }
    }
    if wanted == 0 {
        return None;
    }
    let (start, count) = votes
        .iter()
        .fold((0isize, 0usize), |best, (k, v)| {
            if *v > best.1 { (*k, *v) } else { best }
        });
    if count == 0 || count * 2 < wanted {
        return None;
    }
    let mut matched = Vec::new();
    for (offset, line) in search_owned.iter().enumerate() {
        let value = key(line);
        let index = start + offset as isize;
        if !value.is_empty()
            && index >= 0
            && (index as usize) < lines.len()
            && key(lines[index as usize]) == value
        {
            matched.push(index as usize);
        }
    }
    if matched.is_empty() {
        return None;
    }
    let from = matched[0];
    let to = (matched[matched.len() - 1] + 1).min(from + 12);
    let mut out = String::from("The closest lines in the file:");
    for (offset, line) in lines[from..to.min(lines.len())].iter().enumerate() {
        let line_no = from + offset + 1;
        let truncated = if line.chars().count() > 200 {
            let s: String = line.chars().take(200).collect();
            format!("{s}…")
        } else {
            (*line).to_string()
        };
        out.push_str(&format!("\n{line_no}: {truncated}"));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_and_replace_all() {
        let r = apply_edit("a b a", "a", "x", true).unwrap();
        assert_eq!(r.replacements, 2);
        assert_eq!(r.updated, "x b x");
        let r = apply_edit("a b a", "a", "x", false);
        assert_eq!(r, Err(EditError::Ambiguous(2)));
    }

    #[test]
    fn preserves_crlf_and_bom() {
        let src = "\u{feff}line1\r\nline2\r\nline3\r\n";
        let r = apply_edit(src, "line1\nline2", "one\ntwo", false).unwrap();
        assert_eq!(r.updated, "\u{feff}one\r\ntwo\r\nline3\r\n");
    }

    #[test]
    fn unicode_and_trailing_whitespace_fallbacks() {
        let src = "let s = “hello”;   \nnext\n";
        let r = apply_edit(src, "let s = \"hello\";", "let s = \"hi\";", false).unwrap();
        assert_eq!(r.updated, "let s = \"hi\";   \nnext\n");
        let r = apply_edit("a  \n b\t\nc", "a\n b", "x\ny", false).unwrap();
        assert_eq!(r.updated, "x\ny\nc");
    }

    #[test]
    fn miss_hint_mentions_applied_or_closest_lines() {
        let src = "fn alpha() {\n    let x = 1;\n}\n";
        let hint = miss_hint(src, "fn alpha() {\n    let x = 2;\n}", "let x = 2;").unwrap();
        assert!(hint.contains("closest lines"));
        assert!(hint.contains("1: fn alpha()"));
        let src = "fn alpha() {\n    let x = 1; // long enough replacement line\n}\n";
        let hint = miss_hint(src, "missing", "    let x = 1; // long enough replacement line").unwrap();
        assert!(hint.contains("already in the file"));
    }
}
