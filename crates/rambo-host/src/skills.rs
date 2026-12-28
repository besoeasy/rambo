use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
    pub body: String,
}

/// Simple SKILL.md frontmatter parser (Agent Skills spec subset).
pub fn parse_skill(content: &str, path: &Path) -> Option<Skill> {
    let trimmed = content.trim_start();
    let (name, description, body);
    if let Some(rest) = trimmed.strip_prefix("---") {
        let end = rest.find("\n---")?;
        let front = &rest[..end];
        body = rest[end + 4..].trim_start().to_string();
        let mut n = None;
        let mut d = None;
        for line in front.lines() {
            if let Some((k, v)) = line.split_once(':') {
                let v = v.trim().trim_matches('"').trim_matches('\'').to_string();
                match k.trim() {
                    "name" => n = Some(v),
                    "description" => d = Some(v),
                    _ => {}
                }
            }
        }
        name = n.or_else(|| path.parent().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()))?;
        description = d.unwrap_or_default();
        if description.is_empty() {
            return None;
        }
    } else {
        name = path.parent().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string())?;
        description = String::new();
        body = trimmed.to_string();
    }
    Some(Skill {
        name,
        description,
        path: path.to_path_buf(),
        body,
    })
}

/// Discover `SKILL.md` files under a directory tree.
pub fn discover_in(dir: &Path) -> Vec<Skill> {
    let mut out = Vec::new();
    collect(dir, &mut out, 0);
    out
}

fn collect(dir: &Path, out: &mut Vec<Skill>, depth: usize) {
    if depth > 4 {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            let skill_md = p.join("SKILL.md");
            if skill_md.is_file() {
                if let Ok(text) = fs::read_to_string(&skill_md) {
                    if let Some(s) = parse_skill(&text, &skill_md) {
                        out.push(s);
                    }
                }
            } else {
                collect(&p, out, depth + 1);
            }
        } else if e.file_name() == "SKILL.md" {
            if let Ok(text) = fs::read_to_string(&p) {
                if let Some(s) = parse_skill(&text, &p) {
                    out.push(s);
                }
            }
        }
    }
}

/// Load skills from global dirs + project `.agents/skills` (when trusted).
pub fn load_skills(home: &Path, project: &Path, project_trusted: bool) -> Vec<Skill> {
    let mut dirs: Vec<PathBuf> = vec![home.join("skills")];
    if let Some(h) = dirs::home_dir() {
        dirs.push(h.join(".agents").join("skills"));
    }
    if project_trusted {
        dirs.push(project.join(".agents").join("skills"));
        dirs.push(project.join(".rambo").join("skills"));
    }
    let mut out = Vec::new();
    let mut names = std::collections::BTreeSet::new();
    for d in dirs {
        for s in discover_in(&d) {
            if names.insert(s.name.clone()) {
                out.push(s);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_frontmatter() {
        let s = parse_skill(
            "---\nname: pdf-tools\ndescription: Extract PDFs.\n---\n\n# Body\n",
            Path::new("/x/pdf-tools/SKILL.md"),
        )
        .unwrap();
        assert_eq!(s.name, "pdf-tools");
        assert_eq!(s.description, "Extract PDFs.");
        assert!(s.body.contains("Body"));
    }
}
