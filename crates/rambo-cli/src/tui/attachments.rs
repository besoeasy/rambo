//! `@file` references for the TUI composer: path completion and prompt
//! expansion (`@path` or `@path#start-end`).

use std::fs;
use std::path::{Component, Path};
use walkdir::WalkDir;

const SKIP_DIRS: &[&str] = &[
    ".git", "target", "node_modules", "dist", ".venv", "__pycache__", ".cache", "vendor", ".rambo",
];
const MAX_ATTACH_CHARS: usize = 30_000;
const MAX_RESULTS: usize = 12;

/// Suggest project-relative file paths for an `@...` token.
pub fn suggest_files(project: &Path, query: &str, limit: usize) -> Vec<String> {
    let query = query.trim_start_matches("./").to_lowercase();
    let mut scored: Vec<(u8, String)> = Vec::new();
    let mut seen = 0usize;
    for entry in WalkDir::new(project).into_iter().filter_entry(|e| {
        !(e.file_type().is_dir()
            && SKIP_DIRS.contains(&e.file_name().to_string_lossy().as_ref()))
    }) {
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_file() {
            continue;
        }
        seen += 1;
        if seen > 6000 {
            break;
        }
        let Ok(rel) = entry.path().strip_prefix(project) else { continue };
        let rel = rel.to_string_lossy().replace('\\', "/");
        if rel.is_empty() {
            continue;
        }
        let lower = rel.to_lowercase();
        if !query.is_empty() && !lower.contains(&query) {
            continue;
        }
        let name = lower.rsplit('/').next().unwrap_or(&lower);
        let score = if query.is_empty() {
            1
        } else if lower.starts_with(&query) || name.starts_with(&query) {
            0
        } else if name.contains(&query) {
            1
        } else {
            2
        };
        scored.push((score, rel));
    }
    scored.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.len().cmp(&b.1.len()))
            .then_with(|| a.1.cmp(&b.1))
    });
    let cap = limit.clamp(1, MAX_RESULTS);
    scored.into_iter().take(cap).map(|(_, p)| p).collect()
}

/// Resolve `@path` / `@path#N` / `@path#N-M` tokens in a prompt and append
/// their contents inside an `<attached_files>` block. Returns the original
/// string when there are no valid attachment tokens.
pub fn expand(project: &Path, text: &str) -> Result<String, String> {
    let mut blocks = Vec::new();
    for token in text.split_whitespace() {
        let Some(rest) = token.strip_prefix('@') else { continue };
        if rest.is_empty() || rest.starts_with('@') {
            continue;
        }
        let (rel, range) = parse_reference(rest)?;
        let rel_path = Path::new(&rel);
        if rel_path.is_absolute()
            || rel_path
                .components()
                .any(|c| matches!(c, Component::ParentDir))
        {
            return Err(format!("Attachment must stay inside the project: @{rel}"));
        }
        let full = project.join(rel_path);
        if !full.is_file() {
            return Err(format!("Attachment not found: @{rel} (use @@ for a literal @)"));
        }
        let raw = fs::read(&full).map_err(|e| format!("Cannot read @{rel}: {e}"))?;
        let content = String::from_utf8(raw)
            .map_err(|_| format!("Attachment is not a text file: @{rel}"))?;
        let lines: Vec<&str> = content.lines().collect();
        let (body, label) = if let Some((start, end)) = range {
            let total = lines.len();
            if total == 0 || start > total {
                return Err(format!(
                    "Line range out of bounds for @{rel}: {start}-{end} (file has {total} lines)"
                ));
            }
            let end = end.min(total);
            (
                lines[start - 1..end].join("\n"),
                format!(" (lines {start}-{end})"),
            )
        } else {
            (content.trim_end_matches('\n').to_string(), String::new())
        };
        blocks.push(format!(
            "--- @{rel}{label} ---\n{}\n",
            cap_text(&body, MAX_ATTACH_CHARS)
        ));
    }
    if blocks.is_empty() {
        return Ok(text.to_string());
    }
    Ok(format!(
        "{}\n\n<attached_files>\n{}\n</attached_files>",
        text.trim_end(),
        blocks.join("\n")
    ))
}

fn parse_reference(raw: &str) -> Result<(String, Option<(usize, usize)>), String> {
    let token = raw.trim_end_matches(|c: char| matches!(c, ',' | ';' | ')' | ']' | '}' | ':'));
    let (path, range_spec) = match token.split_once('#') {
        Some((p, r)) => (p, Some(r)),
        None => (token, None),
    };
    if path.is_empty() {
        return Err("Empty @file reference".into());
    }
    let range = match range_spec {
        Some(r) if !r.trim().is_empty() => Some(parse_range(r)?),
        _ => None,
    };
    Ok((path.to_string(), range))
}

fn parse_range(spec: &str) -> Result<(usize, usize), String> {
    let parse_num = |s: &str| -> Option<usize> {
        s.trim()
            .trim_start_matches(['L', 'l'])
            .parse::<usize>()
            .ok()
    };
    if let Some((a, b)) = spec.split_once('-') {
        let (Some(start), Some(end)) = (parse_num(a), parse_num(b)) else {
            return Err(format!("Invalid line range: #{spec}"));
        };
        if start == 0 || end == 0 || start > end {
            return Err(format!("Invalid line range: #{spec}"));
        }
        Ok((start, end))
    } else {
        let Some(n) = parse_num(spec) else {
            return Err(format!("Invalid line number: #{spec}"));
        };
        if n == 0 {
            return Err(format!("Invalid line number: #{spec}"));
        }
        Ok((n, n))
    }
}

fn cap_text(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    out.push_str("\n... [truncated]");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_project() -> std::path::PathBuf {
        let n = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("rambo-attach-{}-{n}", std::process::id()));
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("src/lib.rs"), "one\ntwo\nthree\nfour\n").unwrap();
        dir
    }

    #[test]
    fn expands_full_file_and_range() {
        let root = temp_project();
        let out = expand(&root, "review @src/lib.rs").unwrap();
        assert!(out.contains("review @src/lib.rs"));
        assert!(out.contains("<attached_files>"));
        assert!(out.contains("one\ntwo\nthree\nfour"));
        let ranged = expand(&root, "check @src/lib.rs#2-3").unwrap();
        assert!(ranged.contains("(lines 2-3)"));
        assert!(ranged.contains("two\nthree"));
        assert!(!ranged.contains("four"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn errors_on_missing_or_escaping_path() {
        let root = temp_project();
        assert!(expand(&root, "see @nope.rs").is_err());
        assert!(expand(&root, "see @../secret").is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn suggests_project_files() {
        let root = temp_project();
        let got = suggest_files(&root, "lib", 8);
        assert_eq!(got, vec!["src/lib.rs".to_string()]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ignores_emails_and_literal_at() {
        let root = temp_project();
        let text = "mail me@example.com and @@literal";
        assert_eq!(expand(&root, text).unwrap(), text);
        let _ = fs::remove_dir_all(&root);
    }
}
