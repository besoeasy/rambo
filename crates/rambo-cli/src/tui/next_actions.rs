//! Parse the trailing 3 numbered next-action suggestions from an assistant
//! response so the TUI can show them in a dedicated panel above the composer.

fn parse_numbered(line: &str) -> Option<(u8, String)> {
    let mut s = line.trim();
    if let Some(rest) = s.strip_prefix("- ").or_else(|| s.strip_prefix("* ")) {
        s = rest.trim_start();
    }
    if let Some(rest) = s.strip_prefix("**") {
        s = rest;
    }
    let digits_end = s
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(s.len());
    if digits_end == 0 {
        return None;
    }
    let n: u8 = s[..digits_end].parse().ok()?;
    if !(1..=9).contains(&n) {
        return None;
    }
    let rest = &s[digits_end..];
    let rest = rest
        .strip_prefix('.')
        .or_else(|| rest.strip_prefix(')'))?;
    let mut text = rest.trim_start();
    if let Some(rest) = text.strip_prefix("**") {
        text = rest;
    }
    let text = text.trim().replace("**", "").trim().to_string();
    if text.is_empty() {
        return None;
    }
    Some((n, text))
}

pub fn extract_next_actions(text: &str) -> (String, Vec<String>) {
    let lines: Vec<&str> = text.split('\n').collect();
    let Some(last_nonempty) = lines.iter().rposition(|l| !l.trim().is_empty()) else {
        return (text.to_string(), Vec::new());
    };
    let Some((last_n, _)) = parse_numbered(lines[last_nonempty]) else {
        return (text.to_string(), Vec::new());
    };
    if !(1..=3).contains(&last_n) {
        return (text.to_string(), Vec::new());
    }
    let mut collected: Vec<String> = Vec::new();
    let mut current = last_nonempty;
    let mut first_idx = last_nonempty;
    for expected in (1..=last_n).rev() {
        let Some((num, item)) = parse_numbered(lines[current]) else {
            return (text.to_string(), Vec::new());
        };
        if num != expected {
            return (text.to_string(), Vec::new());
        }
        collected.push(item);
        first_idx = current;
        if expected > 1 {
            if current == 0 {
                return (text.to_string(), Vec::new());
            }
            current -= 1;
            while current > 0 && lines[current].trim().is_empty() {
                current -= 1;
            }
        }
    }
    collected.reverse();
    let mut start = first_idx;
    let mut h = first_idx;
    while h > 0 && lines[h - 1].trim().is_empty() {
        h -= 1;
    }
    if h > 0 {
        let cand = lines[h - 1]
            .trim()
            .trim_start_matches('#')
            .trim()
            .to_lowercase();
        if cand.contains("next action")
            || cand.contains("next step")
            || cand.contains("suggest")
            || cand.contains("do next")
        {
            start = h - 1;
        }
    }
    let mut end = start;
    while end > 0 && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    let body = lines[..end].join("\n").trim_end().to_string();
    (body, collected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_trailing_numbered_list_with_heading() {
        let text = "Updated file.\n\nNext actions:\n1. Run tests\n2. Review diff\n3. Commit changes\n";
        let (body, actions) = extract_next_actions(text);
        assert_eq!(body, "Updated file.");
        assert_eq!(
            actions,
            vec!["Run tests", "Review diff", "Commit changes"]
        );
    }

    #[test]
    fn handles_bold_and_no_heading() {
        let text = "Done.\n1. **Verify** build\n2. Check logs\n3. Push";
        let (body, actions) = extract_next_actions(text);
        assert_eq!(body, "Done.");
        assert_eq!(actions, vec!["Verify build", "Check logs", "Push"]);
    }

    #[test]
    fn leaves_text_without_list_unchanged() {
        let text = "Just an answer.\n\nOptional details.";
        let (body, actions) = extract_next_actions(text);
        assert_eq!(body, text);
        assert!(actions.is_empty());
    }
}
