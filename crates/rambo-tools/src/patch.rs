//! Multi-file unified-diff `patch` tool with validation, dry-run, rollback,
//! formatter integration, and rollback-safe writes.

use crate::resolve;
use crate::util::{arg_str, truncate, MAX_OUTPUT_BYTES};
use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use regex::Regex;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;

pub struct PatchTool;

#[async_trait::async_trait]
impl Tool for PatchTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "patch".into(),
            description: "Apply a unified diff across one or more files atomically. Supports create/update/delete, dry_run, and validation; runs formatter + LSP diagnostics after applying.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "patch": {"type": "string", "description": "Unified diff text (git diff style)"},
                    "dry_run": {"type": "boolean", "description": "Validate and preview without writing"}
                },
                "required": ["patch"]
            }),
        }
    }

    fn sequential(&self) -> bool {
        true
    }

    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(patch) = arg_str(args, "patch") else {
            return ToolResult::err("missing patch");
        };
        let dry_run = args.get("dry_run").and_then(Value::as_bool).unwrap_or(false);
        let files = match parse_patch(&patch) {
            Ok(f) => f,
            Err(e) => return ToolResult::err(format!("patch parse error: {e}")),
        };
        if files.is_empty() {
            return ToolResult::err("no file patches found in diff");
        }
        let mut plans = Vec::new();
        for fp in &files {
            match build_plan(ctx, fp) {
                Ok(p) => plans.push(p),
                Err(e) => return ToolResult::err(e),
            }
        }
        if dry_run {
            let mut out = format!("Dry run: would patch {} file(s):\n", plans.len());
            for p in &plans {
                out.push_str(&format!("{} (+{} -{})\n", p.display, p.added, p.deleted));
            }
            return ToolResult::ok(truncate(&out, MAX_OUTPUT_BYTES));
        }

        let mut guards = Vec::new();
        for p in &plans {
            if !p.existed && !p.delete {
                continue;
            }
            match crate::filelock::mark_file(&ctx.rambo_home, &p.path).await {
                Ok(g) => guards.push(g),
                Err(e) => return ToolResult::err(e),
            }
        }
        let mut backups: Vec<(PathBuf, Option<String>)> = Vec::new();
        for p in &plans {
            backups.push((p.path.clone(), p.old_text.clone()));
            let result = if p.delete {
                if p.path.exists() {
                    fs::remove_file(&p.path).map_err(|e| format!("remove {}: {e}", p.display))
                } else {
                    Ok(())
                }
            } else {
                let mut res = Ok(());
                if let Some(parent) = p.path.parent() {
                    if let Err(e) = fs::create_dir_all(parent) {
                        res = Err(format!("mkdir {}: {e}", parent.display()));
                    }
                }
                if res.is_ok() {
                    res = fs::write(&p.path, p.updated.as_deref().unwrap_or(""))
                        .map_err(|e| format!("write {}: {e}", p.display));
                }
                res
            };
            if let Err(e) = result {
                for (path, old) in backups.into_iter().rev() {
                    if let Some(text) = old {
                        let _ = fs::write(path, text);
                    } else {
                        let _ = fs::remove_file(path);
                    }
                }
                return ToolResult::err(e);
            }
        }
        drop(guards);

        let mut msg = format!("Patched {} file(s):\n", plans.len());
        for p in &plans {
            msg.push_str(&format!("{} (+{} -{})\n", p.display, p.added, p.deleted));
            if !p.delete {
                if let Some(fmt) = &ctx.formatter {
                    if let Some(err) = fmt.format_file(&p.path).await {
                        msg.push_str(&format!("  [formatter] {err}\n"));
                    }
                }
                if let Some(diag) = &ctx.diagnostics {
                    if let Some(d) = diag.diagnostics_for(&p.path).await {
                        msg.push_str(&format!("  {d}\n"));
                    }
                }
            }
        }
        ToolResult::ok(truncate(&msg, MAX_OUTPUT_BYTES))
    }
}

#[derive(Clone, Debug)]
struct FilePatch {
    old_path: String,
    new_path: String,
    hunks: Vec<Hunk>,
}

#[derive(Clone, Debug)]
struct Hunk {
    old_start: usize,
    lines: Vec<(char, String)>,
}

struct Plan {
    path: PathBuf,
    display: String,
    existed: bool,
    old_text: Option<String>,
    delete: bool,
    updated: Option<String>,
    added: usize,
    deleted: usize,
}

fn parse_patch(patch: &str) -> Result<Vec<FilePatch>, String> {
    let lines: Vec<&str> = patch.lines().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i];
        if !line.starts_with("--- ") {
            i += 1;
            continue;
        }
        let old_path = parse_path(line, "--- ")?;
        i += 1;
        if i >= lines.len() || !lines[i].starts_with("+++ ") {
            return Err("expected +++ header after ---".into());
        }
        let new_path = parse_path(lines[i], "+++ ")?;
        i += 1;
        let mut hunks = Vec::new();
        while i < lines.len() {
            let l = lines[i];
            if l.starts_with("diff --git") || l.starts_with("--- ") {
                break;
            }
            if l.starts_with("@@") {
                let (hunk, next) = parse_hunk(&lines, i)?;
                hunks.push(hunk);
                i = next;
            } else {
                i += 1;
            }
        }
        if hunks.is_empty() {
            return Err(format!("no hunks for {old_path}"));
        }
        out.push(FilePatch {
            old_path,
            new_path,
            hunks,
        });
    }
    Ok(out)
}

fn parse_path(line: &str, prefix: &str) -> Result<String, String> {
    let rest = line
        .strip_prefix(prefix)
        .ok_or_else(|| format!("bad header: {line}"))?
        .split('\t')
        .next()
        .unwrap_or("")
        .trim();
    if rest.is_empty() {
        return Err("empty path in diff header".into());
    }
    if rest == "/dev/null" {
        return Ok(rest.to_string());
    }
    let path = rest
        .strip_prefix("a/")
        .or_else(|| rest.strip_prefix("b/"))
        .unwrap_or(rest);
    Ok(path.to_string())
}

fn parse_hunk(lines: &[&str], start: usize) -> Result<(Hunk, usize), String> {
    let re = Regex::new(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@")
        .map_err(|e| e.to_string())?;
    let caps = re
        .captures(lines[start])
        .ok_or_else(|| format!("bad hunk header: {}", lines[start]))?;
    let old_start: usize = caps[1].parse().map_err(|e| format!("bad old_start: {e}"))?;
    let old_count: usize = caps
        .get(2)
        .map(|m| m.as_str().parse().unwrap_or(1))
        .unwrap_or(1);
    let _new_start: usize = caps[3].parse().map_err(|e| format!("bad new_start: {e}"))?;
    let new_count: usize = caps
        .get(4)
        .map(|m| m.as_str().parse().unwrap_or(1))
        .unwrap_or(1);
    let mut hunk = Hunk {
        old_start,
        lines: Vec::new(),
    };
    let mut old_seen = 0usize;
    let mut new_seen = 0usize;
    let mut i = start + 1;
    while i < lines.len() {
        let l = lines[i];
        if old_seen >= old_count && new_seen >= new_count {
            break;
        }
        if l.starts_with('\\') {
            i += 1;
            continue;
        }
        let (kind, text) = if let Some(s) = l.strip_prefix(' ') {
            (' ', s)
        } else if let Some(s) = l.strip_prefix('+') {
            ('+', s)
        } else if let Some(s) = l.strip_prefix('-') {
            ('-', s)
        } else if l.is_empty() {
            (' ', "")
        } else {
            return Err(format!("bad hunk line: {l}"));
        };
        match kind {
            ' ' => {
                old_seen += 1;
                new_seen += 1;
            }
            '+' => new_seen += 1,
            '-' => old_seen += 1,
            _ => {}
        }
        hunk.lines.push((kind, text.to_string()));
        i += 1;
    }
    if old_seen != old_count || new_seen != new_count {
        return Err(format!(
            "hunk counts mismatch at line {}: expected old {old_count}/new {new_count}, got old {old_seen}/new {new_seen}",
            start + 1
        ));
    }
    Ok((hunk, i))
}

fn build_plan(ctx: &ToolContext, fp: &FilePatch) -> Result<Plan, String> {
    let is_new = fp.old_path == "/dev/null";
    let is_delete = fp.new_path == "/dev/null";
    let rel = if is_new { &fp.new_path } else { &fp.old_path };
    let full = resolve(&ctx.cwd, rel);
    let existed = full.exists();
    let old_text = if is_new {
        if existed {
            return Err(format!("new file already exists: {}", full.display()));
        }
        Some(String::new())
    } else {
        Some(
            fs::read_to_string(&full)
                .map_err(|e| format!("read {}: {e}", full.display()))?,
        )
    };
    let source = old_text.clone().unwrap_or_default();
    let ending = file_ending(&source);
    let trailing_newline = source.ends_with('\n') || is_new;
    let mut lines: Vec<String> = if source.is_empty() {
        Vec::new()
    } else {
        source.lines().map(str::to_string).collect()
    };
    let mut delta: isize = 0;
    let mut added = 0usize;
    let mut deleted = 0usize;
    for hunk in &fp.hunks {
        let old_block: Vec<&str> = hunk
            .lines
            .iter()
            .filter(|(k, _)| *k != '+')
            .map(|(_, s)| s.as_str())
            .collect();
        let new_block: Vec<String> = hunk
            .lines
            .iter()
            .filter(|(k, _)| *k != '-')
            .map(|(_, s)| s.clone())
            .collect();
        added += hunk.lines.iter().filter(|(k, _)| *k == '+').count();
        deleted += hunk.lines.iter().filter(|(k, _)| *k == '-').count();
        let base = if hunk.old_start == 0 {
            0usize
        } else {
            hunk.old_start - 1
        };
        let expected = (base as isize + delta).max(0) as usize;
        let pos = locate(&lines, expected, &old_block).ok_or_else(|| {
            format!(
                "hunk mismatch in {} at original line {} (context not found)",
                full.display(),
                hunk.old_start
            )
        })?;
        lines.splice(pos..pos + old_block.len(), new_block.iter().cloned());
        delta += new_block.len() as isize - old_block.len() as isize;
    }
    let mut updated = lines.join(ending);
    if !lines.is_empty() && trailing_newline {
        updated.push_str(ending);
    }
    Ok(Plan {
        path: full.clone(),
        display: full.display().to_string(),
        existed,
        old_text: if is_new { None } else { old_text },
        delete: is_delete,
        updated: Some(updated),
        added,
        deleted,
    })
}

fn locate(lines: &[String], expected: usize, block: &[&str]) -> Option<usize> {
    let matches = |pos: usize| -> bool {
        if pos + block.len() > lines.len() {
            return false;
        }
        block
            .iter()
            .enumerate()
            .all(|(i, want)| lines[pos + i] == *want)
    };
    if matches(expected) {
        return Some(expected);
    }
    for off in 1..=500usize {
        if expected + off <= lines.len() && matches(expected + off) {
            return Some(expected + off);
        }
        if expected >= off && matches(expected - off) {
            return Some(expected - off);
        }
    }
    None
}

fn file_ending(s: &str) -> &'static str {
    let crlf = s.matches("\r\n").count();
    let total_lf = s.matches('\n').count();
    let lf = total_lf.saturating_sub(crlf);
    if crlf > lf {
        "\r\n"
    } else {
        "\n"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rambo_agent::ToolContext;

    #[tokio::test]
    async fn patches_multiple_files_and_dry_run() {
        let dir = std::env::temp_dir().join(format!("rambo-patch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        fs::write(dir.join("b.txt"), "hello\n").unwrap();
        let ctx = ToolContext::new(&dir);
        let tool = PatchTool;
        let diff = "--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n--- a/b.txt\n+++ b/b.txt\n@@ -1 +1,2 @@\n hello\n+world\n";
        let r = tool.execute(&json!({"patch": diff, "dry_run": true}), &ctx).await;
        assert!(!r.is_error, "{}", r.content);
        assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "one\ntwo\nthree\n");
        let r = tool.execute(&json!({"patch": diff}), &ctx).await;
        assert!(!r.is_error, "{}", r.content);
        assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "one\nTWO\nthree\n");
        assert_eq!(fs::read_to_string(dir.join("b.txt")).unwrap(), "hello\nworld\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn creates_and_deletes_files() {
        let dir = std::env::temp_dir().join(format!("rambo-patch-cd-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("old.txt"), "bye\n").unwrap();
        let ctx = ToolContext::new(&dir);
        let tool = PatchTool;
        let diff = "--- /dev/null\n+++ b/new.txt\n@@ -0,0 +1,2 @@\n+hi\n+there\n--- a/old.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-bye\n";
        let r = tool.execute(&json!({"patch": diff}), &ctx).await;
        assert!(!r.is_error, "{}", r.content);
        assert_eq!(fs::read_to_string(dir.join("new.txt")).unwrap(), "hi\nthere\n");
        assert!(!dir.join("old.txt").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
