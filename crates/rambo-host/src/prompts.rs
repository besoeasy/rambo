//! Slash prompt templates: `~/.rambo/prompts/*.md` and trusted
//! `<project>/.rambo/prompts/*.md`. Frontmatter `description:` optional;
//! `{{args}}` is substituted (or args appended when absent).

use crate::config::Paths;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct PromptCommand {
    pub name: String,
    pub description: String,
    pub body: String,
    pub path: PathBuf,
}

pub fn parse_command(name: &str, content: &str, path: &Path) -> Option<PromptCommand> {
    let mut description = String::new();
    let mut body = content.trim().to_string();
    let trimmed = content.trim_start();
    if let Some(rest) = trimmed.strip_prefix("---") {
        if let Some(end) = rest.find("\n---") {
            let front = &rest[..end];
            body = rest[end + 4..].trim_start().to_string();
            for line in front.lines() {
                if let Some(v) = line.strip_prefix("description:") {
                    description = v.trim().trim_matches('"').trim_matches('\'').to_string();
                }
            }
        }
    }
    if description.is_empty() {
        description = body.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().chars().take(80).collect();
    }
    if body.trim().is_empty() {
        return None;
    }
    Some(PromptCommand {
        name: name.to_string(),
        description,
        body,
        path: path.to_path_buf(),
    })
}

fn load_dir(dir: &Path, out: &mut Vec<PromptCommand>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut paths: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "md").unwrap_or(false))
        .collect();
    paths.sort();
    for path in paths {
        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else { continue };
        if out.iter().any(|c| c.name == name) {
            continue;
        }
        if let Ok(content) = fs::read_to_string(&path) {
            if let Some(cmd) = parse_command(name, &content, &path) {
                out.push(cmd);
            }
        }
    }
}

pub fn load_prompt_commands(paths: &Paths, project: &Path, trusted: bool) -> Vec<PromptCommand> {
    let mut out = Vec::new();
    load_dir(&paths.prompts_dir(), &mut out);
    if trusted {
        load_dir(&project.join(".rambo").join("prompts"), &mut out);
    }
    out
}

pub fn expand(template: &str, args: &str) -> String {
    if template.contains("{{args}}") {
        template.replace("{{args}}", args)
    } else if args.trim().is_empty() {
        template.to_string()
    } else {
        format!("{template}\n\n{args}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_frontmatter_and_expands_args() {
        let p = parse_command(
            "review",
            "---\ndescription: Review a patch\n---\nReview this carefully: {{args}}",
            Path::new("/x/review.md"),
        )
        .unwrap();
        assert_eq!(p.description, "Review a patch");
        assert_eq!(expand(&p.body, "src/a.rs"), "Review this carefully: src/a.rs");
        assert_eq!(expand("plain", "tail"), "plain\n\ntail");
    }
}
