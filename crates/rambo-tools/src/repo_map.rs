use crate::util::{MAX_OUTPUT_BYTES, arg_str, truncate};
use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

pub struct RepoMapTool;

#[async_trait::async_trait]
impl Tool for RepoMapTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "repo_map".into(),
            description: "Generate a compact repo map: files + top-level symbols (tree-sitter). Use for orientation before deep reads.".into(),
            parameters: json!({"type":"object","properties":{
                "path":{"type":"string","description":"Root dir (default workspace)"},
                "max_files":{"type":"integer","description":"Max files (default 120)"}
            }}),
        }
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let root = crate::resolve(&ctx.cwd, args.get("path").and_then(Value::as_str).unwrap_or("."));
        let max_files = args.get("max_files").and_then(Value::as_u64).unwrap_or(120) as usize;
        let map = build_repo_map(&root, max_files);
        ToolResult::ok(truncate(&map, MAX_OUTPUT_BYTES))
    }
}

pub fn build_repo_map(root: &Path, max_files: usize) -> String {
    let mut files: Vec<PathBuf> = Vec::new();
    for e in WalkDir::new(root).into_iter().filter_entry(|e| {
        let name = e.file_name().to_string_lossy();
        !(e.file_type().is_dir() && matches!(name.as_ref(), ".git"|"target"|"node_modules"|"dist"|".venv"|"__pycache__"|".cache"|"vendor"))
    }) {
        let Ok(e) = e else { continue };
        if !e.file_type().is_file() { continue; }
        if language_for(e.path()).is_some() { files.push(e.path().to_path_buf()); }
        if files.len() > max_files * 5 { break; }
    }
    files.sort();
    files.truncate(max_files);
    let mut out = format!("Repo map ({} files, root {})\n", files.len(), root.display());
    for f in files {
        let rel = f.strip_prefix(root).unwrap_or(&f).display().to_string();
        let Ok(src) = fs::read_to_string(&f) else { continue; };
        let symbols = extract_symbols(&f, &src);
        out.push_str(&format!("\n{rel}\n"));
        if symbols.is_empty() {
            out.push_str("  (no top-level symbols found)\n");
        } else {
            for s in symbols.iter().take(40) { out.push_str("  "); out.push_str(s); out.push('\n'); }
            if symbols.len() > 40 { out.push_str(&format!("  ... +{} more\n", symbols.len()-40)); }
        }
    }
    out
}

#[derive(Clone, Copy)]
enum Lang { Rust, Python, JavaScript, Go, C }

fn language_for(path: &Path) -> Option<Lang> {
    match path.extension()?.to_str()? {
        "rs" => Some(Lang::Rust),
        "py" => Some(Lang::Python),
        "js" | "jsx" | "mjs" | "cjs" => Some(Lang::JavaScript),
        "ts" | "tsx" => Some(Lang::JavaScript), // close enough for outline
        "go" => Some(Lang::Go),
        "c" | "h" | "cc" | "cpp" | "hpp" => Some(Lang::C),
        _ => None,
    }
}

fn extract_symbols(path: &Path, src: &str) -> Vec<String> {
    let Some(lang) = language_for(path) else { return vec![]; };
    let mut parser = tree_sitter::Parser::new();
    let language = match lang {
        Lang::Rust => tree_sitter_rust::LANGUAGE.into(),
        Lang::Python => tree_sitter_python::LANGUAGE.into(),
        Lang::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        Lang::Go => tree_sitter_go::LANGUAGE.into(),
        Lang::C => tree_sitter_c::LANGUAGE.into(),
    };
    if parser.set_language(&language).is_err() { return vec![]; }
    let Some(tree) = parser.parse(src, None) else { return vec![]; };
    let mut out = Vec::new();
    let root = tree.root_node();
    let mut cursor = root.walk();
    for node in root.named_children(&mut cursor) {
        collect_node(src, node, &mut out, 0);
    }
    out
}

fn collect_node(src: &str, node: tree_sitter::Node, out: &mut Vec<String>, depth: usize) {
    let kind = node.kind();
    let line = node.start_position().row + 1;
    let name = node.child_by_field_name("name").map(|n| text(src, n)).unwrap_or_default();
    let sig = match kind {
        "function_item" => Some(format!("fn {name}()  L{line}")),
        "struct_item" => Some(format!("struct {name}  L{line}")),
        "enum_item" => Some(format!("enum {name}  L{line}")),
        "trait_item" => Some(format!("trait {name}  L{line}")),
        "impl_item" => {
            let t = node.child_by_field_name("type").map(|n| text(src, n)).unwrap_or_default();
            Some(format!("impl {t}  L{line}"))
        }
        "mod_item" => Some(format!("mod {name}  L{line}")),
        "const_item" | "static_item" => Some(format!("const {name}  L{line}")),
        "type_item" => Some(format!("type {name}  L{line}")),
        "function_definition" => {
            // C or Python
            let n = if !name.is_empty() { name.clone() } else {
                node.child_by_field_name("declarator").map(|n| text(src, n)).unwrap_or_default()
            };
            Some(format!("def {n}()  L{line}"))
        }
        "class_definition" => Some(format!("class {name}  L{line}")),
        "method_definition" => Some(format!("method {name}()  L{line}")),
        "function_declaration" => Some(format!("fn {name}()  L{line}")),
        "type_declaration" | "type_alias_declaration" => Some(format!("type {name}  L{line}")),
        "lexical_declaration" | "variable_declaration" => {
            // JS/TS const foo = () => / function
            None
        }
        "export_statement" => {
            // look inside
            let mut c = node.walk();
            for ch in node.named_children(&mut c) { collect_node(src, ch, out, depth); }
            return;
        }
        _ => None,
    };
    if let Some(s) = sig { out.push(s); }
    // recurse into impl blocks / modules shallowly
    if matches!(kind, "impl_item" | "mod_item" | "class_definition") && depth < 1 {
        let mut c = node.walk();
        for ch in node.named_children(&mut c) {
            let ck = ch.kind();
            if matches!(ck, "function_item"|"method_definition"|"function_definition"|"class_definition"|"struct_item"|"enum_item"|"type_item"|"const_item") {
                let name = ch.child_by_field_name("name").map(|n| text(src, n)).unwrap_or_default();
                let line = ch.start_position().row + 1;
                let label = match ck {
                    "function_item"|"function_definition" => format!("  fn {name}()  L{line}"),
                    "method_definition" => format!("  method {name}()  L{line}"),
                    _ => format!("  {ck} {name}  L{line}"),
                };
                out.push(label);
            }
            if ck == "declaration_list" || ck == "block" || ck == "class_body" {
                let mut c2 = ch.walk();
                for g in ch.named_children(&mut c2) { collect_node(src, g, out, depth+1); }
            }
        }
    }
}

fn text(src: &str, node: tree_sitter::Node) -> String {
    src.get(node.byte_range()).unwrap_or("").chars().take(80).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_rust_symbols() {
        let dir = std::env::temp_dir().join(format!("rambo-map-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("lib.rs"), "pub struct Foo;\nimpl Foo { pub fn bar(&self) {} }\nfn main() {}\n").unwrap();
        let map = build_repo_map(&dir, 20);
        assert!(map.contains("struct Foo"));
        assert!(map.contains("fn main()"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
