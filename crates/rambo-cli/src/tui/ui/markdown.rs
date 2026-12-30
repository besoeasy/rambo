//! Compact markdown renderer for assistant and side answers.
//!
//! Supports headings, bullet/numbered lists, checkboxes, blockquotes, rules,
//! fenced code blocks, inline code, bold and italic text.

use crate::tui::ui::theme::Theme;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

/// Render markdown into lines. The first rendered line is prefixed with
/// `marker`; subsequent lines use `indent` so output hangs neatly under it.
pub fn render(
    text: &str,
    theme: &Theme,
    marker: Span<'static>,
    indent: &'static str,
) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = Vec::new();
    let mut first = true;
    let mut in_code = false;

    for raw in text.split('\n') {
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim();

        if let Some(rest) = trimmed.strip_prefix("```") {
            if in_code {
                emit(
                    &mut out,
                    &mut first,
                    &marker,
                    indent,
                    vec![Span::styled("╰─", Style::new().fg(theme.faint))],
                );
                in_code = false;
            } else {
                in_code = true;
                let lang = rest.trim();
                let label = if lang.is_empty() { "code" } else { lang };
                emit(
                    &mut out,
                    &mut first,
                    &marker,
                    indent,
                    vec![
                        Span::styled("╭─ ", Style::new().fg(theme.faint)),
                        Span::styled(label.to_string(), Style::new().fg(theme.dim)),
                    ],
                );
            }
            continue;
        }

        if in_code {
            emit(
                &mut out,
                &mut first,
                &marker,
                indent,
                vec![
                    Span::styled("│ ", Style::new().fg(theme.accent_dim)),
                    Span::styled(line.to_string(), Style::new().fg(theme.code_text)),
                ],
            );
            continue;
        }

        if trimmed.is_empty() {
            out.push(Line::raw(""));
            continue;
        }

        if is_rule(trimmed) {
            emit(
                &mut out,
                &mut first,
                &marker,
                indent,
                vec![Span::styled("─".repeat(24), Style::new().fg(theme.faint))],
            );
            continue;
        }

        if let Some((level, content)) = heading(trimmed) {
            let mut spans = Vec::new();
            let style = if level <= 2 {
                Style::new()
                    .fg(theme.accent_bright)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::new().fg(theme.text).add_modifier(Modifier::BOLD)
            };
            spans.extend(inline(content, theme, style));
            emit(&mut out, &mut first, &marker, indent, spans);
            continue;
        }

        if let Some(rest) = trimmed.strip_prefix('>') {
            let content = rest.strip_prefix(' ').unwrap_or(rest);
            let mut spans = vec![Span::styled("│ ", Style::new().fg(theme.accent_dim))];
            let style = Style::new()
                .fg(theme.muted)
                .add_modifier(Modifier::ITALIC);
            spans.extend(inline(content, theme, style));
            emit(&mut out, &mut first, &marker, indent, spans);
            continue;
        }

        let lead = line
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .map(|c| if c == '\t' { 2 } else { 1 })
            .sum::<usize>()
            .min(12);
        let extra = " ".repeat(lead);

        if let Some(rest) = bullet(trimmed) {
            let mut spans = Vec::new();
            if !extra.is_empty() {
                spans.push(Span::raw(extra));
            }
            let rest = if let Some(r) = rest.strip_prefix("[ ] ") {
                spans.push(Span::styled(
                    "☐ ".to_string(),
                    Style::new().fg(theme.dim).add_modifier(Modifier::BOLD),
                ));
                r
            } else if let Some(r) = rest
                .strip_prefix("[x] ")
                .or_else(|| rest.strip_prefix("[X] "))
            {
                spans.push(Span::styled(
                    "☑ ".to_string(),
                    Style::new().fg(theme.success).add_modifier(Modifier::BOLD),
                ));
                r
            } else {
                spans.push(Span::styled(
                    "• ".to_string(),
                    Style::new().fg(theme.accent).add_modifier(Modifier::BOLD),
                ));
                rest
            };
            spans.extend(inline(rest, theme, Style::new().fg(theme.text)));
            emit(&mut out, &mut first, &marker, indent, spans);
            continue;
        }

        if let Some((prefix, rest)) = numbered(trimmed) {
            let mut spans = Vec::new();
            if !extra.is_empty() {
                spans.push(Span::raw(extra));
            }
            spans.push(Span::styled(
                prefix.to_string(),
                Style::new().fg(theme.accent).add_modifier(Modifier::BOLD),
            ));
            spans.push(Span::raw(" "));
            spans.extend(inline(rest, theme, Style::new().fg(theme.text)));
            emit(&mut out, &mut first, &marker, indent, spans);
            continue;
        }

        let mut spans = Vec::new();
        if !extra.is_empty() {
            spans.push(Span::raw(extra));
        }
        spans.extend(inline(
            trimmed,
            theme,
            Style::new().fg(theme.text),
        ));
        emit(&mut out, &mut first, &marker, indent, spans);
    }

    if in_code {
        emit(
            &mut out,
            &mut first,
            &marker,
            indent,
            vec![Span::styled("╰─", Style::new().fg(theme.faint))],
        );
    }

    // Avoid letting a single trailing newline create a dangling empty line.
    if out.len() > 1 && matches!(out.last(), Some(l) if l.spans.is_empty()) {
        out.pop();
    }
    out
}

fn emit(
    out: &mut Vec<Line<'static>>,
    first: &mut bool,
    marker: &Span<'static>,
    indent: &'static str,
    spans: Vec<Span<'static>>,
) {
    let mut all = Vec::new();
    if *first {
        all.push(marker.clone());
        *first = false;
    } else if !indent.is_empty() {
        all.push(Span::raw(indent));
    }
    all.extend(spans);
    out.push(Line::from(all));
}

fn is_rule(s: &str) -> bool {
    let Some(first) = s.chars().next() else {
        return false;
    };
    s.len() >= 3 && matches!(first, '-' | '*' | '_') && s.chars().all(|c| c == first)
}

fn heading(s: &str) -> Option<(usize, &str)> {
    let hashes = s.chars().take_while(|c| *c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = s[hashes..].strip_prefix(' ')?;
    Some((hashes, rest.trim()))
}

fn bullet(s: &str) -> Option<&str> {
    for p in ["- ", "* ", "+ "] {
        if let Some(rest) = s.strip_prefix(p) {
            return Some(rest);
        }
    }
    None
}

fn numbered(s: &str) -> Option<(&str, &str)> {
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    let after = &s[digits..];
    if let Some(rest) = after.strip_prefix(". ") {
        return Some((&s[..digits + 1], rest));
    }
    if let Some(rest) = after.strip_prefix(") ") {
        return Some((&s[..digits + 1], rest));
    }
    None
}

/// Parse inline markdown (code, bold, italic) into styled spans.
pub fn inline(text: &str, theme: &Theme, base: Style) -> Vec<Span<'static>> {
    let chars: Vec<char> = text.chars().collect();
    let mut spans = Vec::new();
    let mut buf = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '`' {
            if let Some(end) = find_char(&chars, i + 1, '`') {
                flush(&mut spans, &mut buf, base);
                let code: String = chars[i + 1..end].iter().collect();
                spans.push(Span::styled(
                    code,
                    Style::new()
                        .fg(theme.code_fg)
                        .bg(theme.code_bg)
                        .add_modifier(Modifier::BOLD),
                ));
                i = end + 1;
                continue;
            }
        }
        if chars[i] == '*' && i + 1 < chars.len() && chars[i + 1] == '*' {
            if let Some(end) = find_double_star(&chars, i + 2) {
                flush(&mut spans, &mut buf, base);
                let inner: String = chars[i + 2..end].iter().collect();
                let bold = base.add_modifier(Modifier::BOLD);
                spans.extend(inline(&inner, theme, bold));
                i = end + 2;
                continue;
            }
        }
        if chars[i] == '*'
            && (i + 1 >= chars.len() || chars[i + 1] != '*')
            && i + 1 < chars.len()
            && !chars[i + 1].is_whitespace()
        {
            if let Some(end) = find_single_star(&chars, i + 1) {
                flush(&mut spans, &mut buf, base);
                let inner: String = chars[i + 1..end].iter().collect();
                let italic = base.add_modifier(Modifier::ITALIC);
                spans.extend(inline(&inner, theme, italic));
                i = end + 1;
                continue;
            }
        }
        buf.push(chars[i]);
        i += 1;
    }
    flush(&mut spans, &mut buf, base);
    if spans.is_empty() {
        spans.push(Span::styled(String::new(), base));
    }
    spans
}

fn flush(spans: &mut Vec<Span<'static>>, buf: &mut String, style: Style) {
    if !buf.is_empty() {
        spans.push(Span::styled(std::mem::take(buf), style));
    }
}

fn find_char(chars: &[char], from: usize, target: char) -> Option<usize> {
    (from..chars.len()).find(|&i| chars[i] == target)
}

fn find_double_star(chars: &[char], from: usize) -> Option<usize> {
    let mut i = from;
    while i + 1 < chars.len() {
        if chars[i] == '*' && chars[i + 1] == '*' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn find_single_star(chars: &[char], from: usize) -> Option<usize> {
    let mut i = from;
    while i < chars.len() {
        if chars[i] == '*' && (i + 1 >= chars.len() || chars[i + 1] != '*') {
            if i > from && !chars[i - 1].is_whitespace() {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::ui::theme::Theme;

    fn plain(lines: &[Line<'_>]) -> String {
        lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn renders_markdown_blocks() {
        let theme = Theme::basic();
        let text = "# Heading\n\n- **bold** item with `code`\n1. First\n> quoted\n\n```rust\nfn main() {}\n```";
        let lines = render(
            text,
            &theme,
            Span::raw("✦ "),
            "  ",
        );
        let out = plain(&lines);
        assert!(out.contains("Heading"));
        assert!(out.contains("• bold item with code"));
        assert!(out.contains("1. First"));
        assert!(out.contains("│ quoted"));
        assert!(out.contains("╭─ rust"));
        assert!(out.contains("│ fn main() {}"));
        assert!(out.contains("╰─"));
        assert!(!out.contains("**"));
        assert!(!out.contains("`"));
        assert!(!out.contains("```"));
    }

    #[test]
    fn checkboxes_and_rules() {
        let theme = Theme::basic();
        let text = "- [ ] todo\n- [x] done\n---";
        let out = plain(&render(text, &theme, Span::raw(""), ""));
        assert!(out.contains("☐ todo"));
        assert!(out.contains("☑ done"));
        assert!(out.contains("────"));
    }

    #[test]
    fn unterminated_markup_is_preserved() {
        let theme = Theme::basic();
        let spans = inline("**open and `tick", &theme, Style::new());
        let text: String = spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(text, "**open and `tick");
    }

    #[test]
    fn applies_bold_and_code_styles() {
        let theme = Theme::basic();
        let spans = inline("a **b** `c` *d*", &theme, Style::new());
        let joined: String = spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(joined, "a b c d");
        assert!(spans
            .iter()
            .any(|s| s.content.as_ref() == "b" && s.style.add_modifier.contains(Modifier::BOLD)));
        assert!(spans
            .iter()
            .any(|s| s.content.as_ref() == "c" && s.style.fg == Some(theme.code_fg)));
        assert!(spans
            .iter()
            .any(|s| s.content.as_ref() == "d" && s.style.add_modifier.contains(Modifier::ITALIC)));
    }
}
