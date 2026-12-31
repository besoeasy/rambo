//! `@file` references for the TUI composer: path completion and prompt
//! expansion (`@path` or `@path#start-end`).

use rambo_ai::ImageAttachment;
use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use walkdir::WalkDir;

const SKIP_DIRS: &[&str] = &[
    ".git", "target", "node_modules", "dist", ".venv", "__pycache__", ".cache", "vendor", ".rambo",
];
const MAX_ATTACH_CHARS: usize = 30_000;
const MAX_RESULTS: usize = 12;
const MAX_IMAGE_BYTES: u64 = 8 * 1024 * 1024;

/// Result of expanding `@file` references in a prompt.
#[derive(Clone, Debug, Default)]
pub struct Expanded {
    pub text: String,
    pub images: Vec<ImageAttachment>,
}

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
/// text file contents inside an `<attached_files>` block. Image paths are
/// returned as inline attachments (and left as `@path` markers in the text).
pub fn expand_with_images(project: &Path, text: &str) -> Result<Expanded, String> {
    let mut blocks = Vec::new();
    let mut images = Vec::new();
    let mut seen_images = HashSet::new();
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
        if image_mime_for_path(&full).is_some() {
            if range.is_some() {
                return Err(format!("Line ranges are not supported for images: @{rel}"));
            }
            if seen_images.insert(rel.clone()) {
                let image = read_image_file(&full)
                    .map_err(|e| format!("Cannot attach @{rel}: {e}"))?;
                images.push(image);
            }
            continue;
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
    let out = if blocks.is_empty() {
        text.to_string()
    } else {
        format!(
            "{}\n\n<attached_files>\n{}\n</attached_files>",
            text.trim_end(),
            blocks.join("\n")
        )
    };
    Ok(Expanded { text: out, images })
}

/// Expand references to prompt text, ignoring image attachments.
pub fn expand(project: &Path, text: &str) -> Result<String, String> {
    Ok(expand_with_images(project, text)?.text)
}

/// Read an image file into a base64 attachment, enforcing size and type limits.
pub fn read_image_file(path: &Path) -> Result<ImageAttachment, String> {
    let meta = fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > MAX_IMAGE_BYTES {
        return Err(format!(
            "image is {} KB (max {} KB)",
            (meta.len() + 1023) / 1024,
            MAX_IMAGE_BYTES / 1024
        ));
    }
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let mime = sniff_image_mime(&bytes)
        .or_else(|| image_mime_for_path(path))
        .ok_or_else(|| "unsupported image type (use png, jpg, gif, webp, or bmp)".to_string())?;
    Ok(ImageAttachment { mime: mime.to_string(), base64: encode_base64(&bytes) })
}

/// Resolve a pasted path (absolute or project-relative) to an image, if it is one.
pub fn resolve_image_path(project: &Path, raw: &str) -> Option<PathBuf> {
    let raw = raw.trim().trim_matches('"').trim_matches('\'');
    if raw.is_empty() || raw.contains('\n') {
        return None;
    }
    let p = Path::new(raw);
    let full = if p.is_absolute() { p.to_path_buf() } else { project.join(p) };
    if !full.is_file() || image_mime_for_path(&full).is_none() {
        return None;
    }
    Some(full)
}

/// Grab an image from the system clipboard (Wayland or X11).
pub fn clipboard_image() -> Option<(ImageAttachment, String)> {
    if let Some(out) = clipboard_image_wayland() {
        return Some(out);
    }
    clipboard_image_x11()
}

fn clipboard_image_wayland() -> Option<(ImageAttachment, String)> {
    let raw = run_capture("wl-paste", &["--list-types"]).ok()?;
    let types = String::from_utf8_lossy(&raw);
    let mime = pick_image_mime(types.lines())?;
    let raw = run_capture("wl-paste", &["--no-newline", "--type", &mime]).ok()?;
    finish_clipboard_image(&mime, raw)
}

fn clipboard_image_x11() -> Option<(ImageAttachment, String)> {
    let raw = run_capture("xclip", &["-selection", "clipboard", "-t", "TARGETS", "-o"]).ok()?;
    let types = String::from_utf8_lossy(&raw);
    let mime = pick_image_mime(types.lines())?;
    let raw = run_capture("xclip", &["-selection", "clipboard", "-t", &mime, "-o"]).ok()?;
    finish_clipboard_image(&mime, raw)
}

fn finish_clipboard_image(mime: &str, bytes: Vec<u8>) -> Option<(ImageAttachment, String)> {
    if bytes.is_empty() || bytes.len() as u64 > MAX_IMAGE_BYTES {
        return None;
    }
    let mime = sniff_image_mime(&bytes).unwrap_or(mime);
    Some((
        ImageAttachment { mime: mime.to_string(), base64: encode_base64(&bytes) },
        "clipboard".into(),
    ))
}

fn pick_image_mime<'a>(lines: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut found: Vec<String> = lines
        .map(|l| l.trim().to_string())
        .filter(|l| l.starts_with("image/"))
        .collect();
    if found.is_empty() {
        return None;
    }
    if let Some(png) = found.iter().find(|m| *m == "image/png") {
        return Some(png.clone());
    }
    found.sort_by_key(|m| match m.as_str() {
        "image/jpeg" => 0,
        "image/webp" => 1,
        "image/gif" => 2,
        _ => 3,
    });
    found.into_iter().next()
}

/// Read plain text from the clipboard when no image is present.
pub fn clipboard_text() -> Option<String> {
    for (bin, args) in [
        ("wl-paste", &["--no-newline"][..]),
        ("xclip", &["-selection", "clipboard", "-o"][..]),
    ] {
        if let Ok(raw) = run_capture(bin, args) {
            if let Ok(s) = String::from_utf8(raw) {
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
    }
    None
}

fn run_capture(bin: &str, args: &[&str]) -> Result<Vec<u8>, std::io::Error> {
    let out = Command::new(bin).args(args).output()?;
    if !out.status.success() {
        return Err(std::io::Error::other("command failed"));
    }
    Ok(out.stdout)
}

fn image_mime_for_path(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        _ => None,
    }
}

fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        return Some("image/png");
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some("image/jpeg");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if bytes.starts_with(b"BM") {
        return Some("image/bmp");
    }
    None
}

/// Standard base64 with padding (small local encoder avoids a dependency).
pub fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 63) as usize] as char } else { '=' });
    }
    out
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
    fn attaches_images_and_encodes_base64() {
        let root = temp_project();
        let png = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3];
        fs::write(root.join("shot.png"), png).unwrap();
        let out = expand_with_images(&root, "describe @shot.png").unwrap();
        assert_eq!(out.text, "describe @shot.png");
        assert_eq!(out.images.len(), 1);
        assert_eq!(out.images[0].mime, "image/png");
        assert_eq!(out.images[0].base64, encode_base64(&png));
        assert_eq!(encode_base64(b"hello"), "aGVsbG8=");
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
