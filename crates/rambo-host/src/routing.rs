//! Lightweight role router: choose smart / balanced / small based on the
//! prompt shape and TUI mode so cheap models handle simple tasks.

use crate::config::ModelRole;

pub fn select_role(prompt: &str, mode: Option<&str>) -> ModelRole {
    let text = prompt.trim();
    let lower = text.to_lowercase();
    if mode.map(|m| m.eq_ignore_ascii_case("plan")).unwrap_or(false) {
        return ModelRole::Smart;
    }
    let words = text.split_whitespace().count();
    let has_code = text.contains("```")
        || lower.contains("fn ")
        || lower.contains("class ")
        || lower.contains("def ")
        || lower.contains("import ");
    let complex_words = [
        "refactor",
        "architect",
        "design",
        "implement",
        "debug",
        "migrate",
        "review",
        "test",
        "optimize",
        "performance",
        "security",
        "concurrency",
        "multi-file",
        "fix",
        "analyze",
        "plan",
        "integrate",
        "rewrite",
        "upgrade",
        "diagnose",
        "investigate",
        "build",
        "create",
        "add ",
    ];
    let complex_hits = complex_words.iter().filter(|w| lower.contains(**w)).count();
    if has_code || words > 60 || text.len() > 350 || complex_hits >= 2 {
        ModelRole::Smart
    } else if words <= 10 && complex_hits == 0 {
        ModelRole::Small
    } else {
        ModelRole::Balanced
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_simple_and_complex_prompts() {
        assert_eq!(select_role("what is rust", Some("build")), ModelRole::Small);
        assert_eq!(select_role("hi", Some("build")), ModelRole::Small);
        assert_eq!(
            select_role("refactor the parser and fix the failing tests", Some("build")),
            ModelRole::Smart
        );
        assert_eq!(select_role("anything", Some("plan")), ModelRole::Smart);
        assert_eq!(
            select_role("summarize the architecture of this project and list trade-offs", Some("build")),
            ModelRole::Balanced
        );
    }
}
