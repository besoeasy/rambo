use crate::util::*;
use crate::resolve;
use globset::Glob;
use ignore::WalkBuilder;
use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use regex::{Regex, RegexBuilder};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use walkdir::WalkDir;

fn skip_dir(name: &str) -> bool {
    matches!(name, ".git" | "target" | "node_modules" | ".venv" | "__pycache__")
}

pub struct ReadTool;

#[async_trait::async_trait]
impl Tool for ReadTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "read".into(),
            description: "Read a text file. Returns numbered lines; use offset/limit for large files.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "File path (relative to workspace or absolute)"},
                    "offset": {"type": "integer", "description": "1-based start line"},
                    "limit": {"type": "integer", "description": "Max lines to return"}
                },
                "required": ["path"]
            }),
        }
    }

    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(path) = arg_str(args, "path") else {
            return ToolResult::err("missing path");
        };
        let full = resolve(&ctx.cwd, &path);
        let bytes = match fs::read(&full) {
            Ok(b) => b,
            Err(e) => return ToolResult::err(format!("read {}: {e}", full.display())),
        };
        let text = String::from_utf8_lossy(&bytes);
        let all: Vec<&str> = text.lines().collect();
        let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(1).max(1) as usize;
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .map(|v| v as usize)
            .unwrap_or(MAX_FILE_LINES)
            .min(MAX_FILE_LINES);
        let start = (offset - 1).min(all.len());
        let end = (start + limit).min(all.len());
        let mut out = String::new();
        for (i, line) in all[start..end].iter().enumerate() {
            out.push_str(&format!("{:>5}\t{}\n", start + i + 1, line));
        }
        if all.len() > end {
            out.push_str(&format!("… {} more lines\n", all.len() - end));
        }
        ToolResult::ok(truncate(&out, MAX_OUTPUT_BYTES))
    }
}

pub struct WriteTool;

#[async_trait::async_trait]
impl Tool for WriteTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "write".into(),
            description: "Create or overwrite a file with the given content.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "content": {"type": "string"}
                },
                "required": ["path", "content"]
            }),
        }
    }

    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(path) = arg_str(args, "path") else {
            return ToolResult::err("missing path");
        };
        let Some(content) = arg_str(args, "content") else {
            return ToolResult::err("missing content");
        };
        let full = resolve(&ctx.cwd, &path);
        if let Some(parent) = full.parent() {
            if let Err(e) = fs::create_dir_all(parent) {
                return ToolResult::err(format!("mkdir {}: {e}", parent.display()));
            }
        }
        // Mark before editing: held >=5s after the write (see filelock),
        // so no two Rambo instances edit this file at once. The guard
        // drops at return; release is deferred past the minimum hold.
        let _mark = match crate::filelock::mark_file(&ctx.rambo_home, &full).await {
            Ok(m) => m,
            Err(e) => return ToolResult::err(e),
        };
        if let Err(e) = fs::write(&full, &content) {
            return ToolResult::err(format!("write {}: {e}", full.display()));
        }
        let mut msg = format!("Wrote {}", full.display());
        if let Some(fmt) = &ctx.formatter {
            if let Some(err) = fmt.format_file(&full).await {
                msg.push_str("\n\n[formatter] ");
                msg.push_str(&err);
            }
        }
        let final_content = fs::read_to_string(&full).unwrap_or_else(|_| content.clone());
        let lines = line_count(&final_content);
        msg.push_str(&format!(" ({lines} lines){}", module_hint(lines)));
        if let Some(diag) = &ctx.diagnostics {
            if let Some(d) = diag.diagnostics_for(&full).await {
                msg.push_str("\n\n");
                msg.push_str(&d);
            }
        }
        ToolResult::ok(msg)
    }
}

pub struct EditTool;

#[async_trait::async_trait]
impl Tool for EditTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "edit".into(),
            description: "Replace text in an existing file. Matches exactly, then falls back to typographic quote/dash/space normalization and trailing-whitespace-insensitive lines; preserves CRLF/LF and BOM. Use text from read output without line-number prefixes. Fails if ambiguous unless replace_all.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "old_string": {"type": "string"},
                    "new_string": {"type": "string"},
                    "replace_all": {"type": "boolean"}
                },
                "required": ["path", "old_string", "new_string"]
            }),
        }
    }

    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let (Some(path), Some(old), Some(new)) = (
            arg_str(args, "path"),
            arg_str(args, "old_string"),
            arg_str(args, "new_string"),
        ) else {
            return ToolResult::err("missing path/old_string/new_string");
        };
        if old.is_empty() {
            return ToolResult::err("old_string is empty");
        }
        let full = resolve(&ctx.cwd, &path);
        // Mark before reading for edit: the read-modify-write window is
        // the critical section another instance must not interleave with.
        let _mark = match crate::filelock::mark_file(&ctx.rambo_home, &full).await {
            Ok(m) => m,
            Err(e) => return ToolResult::err(e),
        };
        let text = match fs::read_to_string(&full) {
            Ok(t) => t,
            Err(e) => return ToolResult::err(format!("read {}: {e}", full.display())),
        };
        let replace_all = args.get("replace_all").and_then(Value::as_bool).unwrap_or(false);
        let outcome = match crate::edit_match::apply_edit(&text, &old, &new, replace_all) {
            Ok(outcome) => outcome,
            Err(crate::edit_match::EditError::Identical) => {
                return ToolResult::err("No changes to apply: old_string and new_string are identical.");
            }
            Err(crate::edit_match::EditError::EmptyOld) => {
                return ToolResult::err("old_string is empty");
            }
            Err(crate::edit_match::EditError::Ambiguous(n)) => {
                return ToolResult::err(format!(
                    "old_string occurs {n} times in {}; pass replace_all or add context",
                    full.display()
                ));
            }
            Err(crate::edit_match::EditError::NotFound(hint)) => {
                let extra = hint.map(|h| format!("\n\n{h}")).unwrap_or_default();
                return ToolResult::err(format!(
                    "old_string not found in {}. It must match exactly, including whitespace and indentation.{extra}",
                    full.display()
                ));
            }
        };
        let crate::edit_match::EditOutcome { updated, replacements } = outcome;
        if let Err(e) = fs::write(&full, &updated) {
            return ToolResult::err(format!("write {}: {e}", full.display()));
        }
        let mut msg = format!("Edited {}", full.display());
        if let Some(fmt) = &ctx.formatter {
            if let Some(err) = fmt.format_file(&full).await {
                msg.push_str("\n\n[formatter] ");
                msg.push_str(&err);
            }
        }
        let final_content = fs::read_to_string(&full).unwrap_or_else(|_| updated.clone());
        let lines = line_count(&final_content);
        msg.push_str(&format!(
            " ({replacements} replacement(s), {lines} lines){}",
            module_hint(lines)
        ));
        if let Some(diag) = &ctx.diagnostics {
            if let Some(d) = diag.diagnostics_for(&full).await {
                msg.push_str("\n\n");
                msg.push_str(&d);
            }
        }
        ToolResult::ok(msg)
    }
}

pub struct GrepTool;

#[async_trait::async_trait]
impl Tool for GrepTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "grep".into(),
            description: "Search file contents. Returns path:line:text matches (or matching file paths with files_only).".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string"},
                    "path": {"type": "string", "description": "File or directory (default: workspace)"},
                    "include": {"type": "string", "description": "Optional glob filter e.g. *.rs"},
                    "literal": {"type": "boolean", "description": "Treat pattern as literal text (default false)"},
                    "case_insensitive": {"type": "boolean", "description": "Case-insensitive match (default false)"},
                    "context": {"type": "integer", "description": "Context lines before/after each match (default 0)"},
                    "limit": {"type": "integer", "description": "Max matches/files returned (default 200)"},
                    "files_only": {"type": "boolean", "description": "Return only matching file paths (default false)"}
                },
                "required": ["pattern"]
            }),
        }
    }

    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(pattern) = arg_str(args, "pattern") else {
            return ToolResult::err("missing pattern");
        };
        let literal = args.get("literal").and_then(Value::as_bool).unwrap_or(false);
        let case_insensitive = args
            .get("case_insensitive")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let context = args
            .get("context")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(20) as usize;
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(200)
            .clamp(1, 2000) as usize;
        let files_only = args.get("files_only").and_then(Value::as_bool).unwrap_or(false);

        let pat = if literal { regex::escape(&pattern) } else { pattern.clone() };
        let re = match RegexBuilder::new(&pat).case_insensitive(case_insensitive).build() {
            Ok(r) => r,
            Err(e) => return ToolResult::err(format!("bad regex: {e}")),
        };

        let root = resolve(&ctx.cwd, args.get("path").and_then(Value::as_str).unwrap_or("."));
        let include = arg_str(args, "include").and_then(|g| Glob::new(&g).ok().map(|g| g.compile_matcher()));

        let mut out = String::new();
        let mut hits: usize = 0;

        let scan_file = |path: &Path, out: &mut String, hits: &mut usize| {
            if let Some(g) = &include {
                if !g.is_match(path) {
                    return;
                }
            }
            let Ok(bytes) = fs::read(path) else { return };
            if bytes.len() > 2_000_000 {
                return;
            }
            // Skip likely binary files.
            if bytes.iter().take(8192).any(|b| *b == 0) {
                return;
            }
            let text = String::from_utf8_lossy(&bytes);
            let lines: Vec<&str> = text.lines().collect();

            if files_only {
                if lines.iter().any(|l| re.is_match(l)) {
                    out.push_str(&format!("{}\n", path.display()));
                    *hits += 1;
                }
                return;
            }

            let mut last_end: usize = 0;
            let mut first_group = true;
            for (i, line) in lines.iter().enumerate() {
                if !re.is_match(line) {
                    continue;
                }
                let start = i.saturating_sub(context);
                let end = (i + context + 1).min(lines.len());
                if !first_group && start > last_end {
                    out.push_str("--\n");
                }
                let from = if start < last_end { last_end } else { start };
                for j in from..end {
                    if j == i {
                        out.push_str(&format!("{}:{}:{}\n", path.display(), j + 1, lines[j]));
                    } else {
                        out.push_str(&format!("{}-{}-{}\n", path.display(), j + 1, lines[j]));
                    }
                }
                last_end = end;
                first_group = false;
                *hits += 1;
                if *hits >= limit {
                    return;
                }
            }
        };

        if root.is_file() {
            scan_file(&root, &mut out, &mut hits);
        } else {
            let walker = WalkBuilder::new(&root)
                .hidden(false)
                .git_ignore(true)
                .git_global(true)
                .git_exclude(true)
                .follow_links(false)
                .filter_entry(|e| {
                    !e.file_type().is_some_and(|t| t.is_dir())
                        || !skip_dir(&e.file_name().to_string_lossy())
                })
                .build();
            for entry in walker {
                let Ok(entry) = entry else { continue };
                let Some(ft) = entry.file_type() else { continue };
                if !ft.is_file() {
                    continue;
                }
                scan_file(entry.path(), &mut out, &mut hits);
                if hits >= limit {
                    out.push_str(&format!("… limit {limit} matches\n"));
                    break;
                }
            }
        }

        if hits == 0 {
            out.push_str("No matches.");
        } else if hits >= limit && !out.contains("… limit") {
            out.push_str(&format!("… limit {limit} matches\n"));
        }
        ToolResult::ok(truncate(&out, MAX_OUTPUT_BYTES))
    }
}

pub struct GlobTool;

#[async_trait::async_trait]
impl Tool for GlobTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "glob".into(),
            description: "Find files/directories matching a glob pattern.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string", "description": "Glob e.g. **/*.rs"},
                    "path": {"type": "string", "description": "Root directory (default: workspace)"}
                },
                "required": ["pattern"]
            }),
        }
    }

    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(pattern) = arg_str(args, "pattern") else {
            return ToolResult::err("missing pattern");
        };
        let matcher = match Glob::new(&pattern) {
            Ok(g) => g.compile_matcher(),
            Err(e) => return ToolResult::err(format!("bad glob: {e}")),
        };
        let root = resolve(&ctx.cwd, args.get("path").and_then(Value::as_str).unwrap_or("."));
        let mut out = String::new();
        let mut n = 0;
        for entry in WalkDir::new(&root).into_iter().filter_entry(|e| {
            !e.file_type().is_dir() || !skip_dir(&e.file_name().to_string_lossy())
        }) {
            let Ok(entry) = entry else { continue };
            let rel = entry.path().strip_prefix(&root).unwrap_or(entry.path());
            if matcher.is_match(rel) {
                out.push_str(&format!("{}\n", entry.path().display()));
                n += 1;
                if n >= 500 {
                    out.push_str("… limit 500 results\n");
                    break;
                }
            }
        }
        if n == 0 {
            out.push_str("No matches.");
        }
        ToolResult::ok(truncate(&out, MAX_OUTPUT_BYTES))
    }
}

pub struct LsTool;

#[async_trait::async_trait]
impl Tool for LsTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "ls".into(),
            description: "List directory contents.".into(),
            parameters: json!({
                "type": "object",
                "properties": {"path": {"type": "string", "description": "Directory (default: workspace)"}}
            }),
        }
    }

    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let dir = resolve(&ctx.cwd, args.get("path").and_then(Value::as_str).unwrap_or("."));
        let Ok(rd) = fs::read_dir(&dir) else {
            return ToolResult::err(format!("not a directory: {}", dir.display()));
        };
        let mut names: Vec<String> = rd
            .filter_map(|e| e.ok())
            .map(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                if e.path().is_dir() { format!("{name}/") } else { name }
            })
            .collect();
        names.sort();
        if names.is_empty() {
            ToolResult::ok("(empty)")
        } else {
            ToolResult::ok(truncate(&names.join("\n"), MAX_OUTPUT_BYTES))
        }
    }
}

// Silence unused import when Path used only in some builds.
#[allow(dead_code)]
fn _keep(_p: &Path) {}
