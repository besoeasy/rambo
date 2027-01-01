//! Web tools: fetch a URL as readable text, and search the web via
//! DuckDuckGo HTML results (no API key required).

use crate::util::arg_str;
use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use regex::Regex;
use serde_json::{Value, json};
use std::time::Duration;

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent("Mozilla/5.0 (X11; Linux x86_64) Rambo/0.1")
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn decode_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&nbsp;", " ")
}

pub(crate) fn html_to_text(html: &str) -> String {
    let scripts = Regex::new(r"(?is)<script.*?</script>|<style.*?</style>").unwrap();
    let tags = Regex::new(r"(?s)<[^>]+>").unwrap();
    let without = scripts.replace_all(html, " ");
    let text = tags.replace_all(&without, "\n");
    let decoded = decode_entities(&text);
    let mut out = String::new();
    for line in decoded.lines() {
        let line = collapse_ws(line);
        if line.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&line);
    }
    out
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn encode_query(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn normalize_href(href: &str) -> String {
    let href = decode_entities(href);
    let raw = if let Some(pos) = href.find("uddg=") {
        let rest = &href[pos + 5..];
        let enc = rest.split('&').next().unwrap_or(rest);
        percent_decode(enc)
    } else {
        href.clone()
    };
    if let Some(rest) = raw.strip_prefix("//") {
        format!("https://{rest}")
    } else if raw.starts_with("/l/?") {
        raw
    } else {
        raw
    }
}

pub(crate) fn parse_ddg(html: &str, limit: usize) -> Vec<(String, String)> {
    let re = Regex::new(r#"(?is)<a[^>]*class="result__a"[^>]*href="([^"]+)"[^>]*>(.*?)</a>"#).unwrap();
    let re_alt = Regex::new(r#"(?is)<a[^>]*href="([^"]+)"[^>]*class="result__a"[^>]*>(.*?)</a>"#).unwrap();
    let tags = Regex::new(r"(?s)<[^>]+>").unwrap();
    let mut out = Vec::new();
    for caps in re.captures_iter(html).chain(re_alt.captures_iter(html)) {
        let href = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let title_raw = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        let title = collapse_ws(&decode_entities(&tags.replace_all(title_raw, "")));
        let url = normalize_href(href);
        if title.is_empty() || url.is_empty() || out.iter().any(|(_, u)| u == &url) {
            continue;
        }
        out.push((title, url));
        if out.len() >= limit {
            break;
        }
    }
    out
}

pub struct WebFetchTool;

#[async_trait::async_trait]
impl Tool for WebFetchTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "web_fetch".into(),
            description: "Fetch a URL and return readable text (HTML is stripped). Use for docs, issues, articles and APIs.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "url": {"type": "string", "description": "http(s) URL"},
                    "max_chars": {"type": "integer", "description": "Optional max characters (1000-40000, default 12000)"}
                },
                "required": ["url"]
            }),
        }
    }
    async fn execute(&self, args: &Value, _ctx: &ToolContext) -> ToolResult {
        let Some(url) = arg_str(args, "url") else { return ToolResult::err("missing url") };
        let url = url.trim();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return ToolResult::err("url must start with http:// or https://");
        }
        let max_chars = args
            .get("max_chars")
            .and_then(Value::as_u64)
            .unwrap_or(12000)
            .clamp(1000, 40000) as usize;
        match client().get(url).send().await {
            Ok(resp) => {
                let status = resp.status();
                let final_url = resp.url().to_string();
                let content_type = resp
                    .headers()
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                let body = match resp.text().await {
                    Ok(t) => t,
                    Err(e) => return ToolResult::err(format!("read body failed: {e}")),
                };
                let text = if content_type.contains("html") || body.trim_start().starts_with('<') {
                    html_to_text(&body)
                } else {
                    body
                };
                let mut text = text;
                let mut truncated = false;
                if text.chars().count() > max_chars {
                    text = text.chars().take(max_chars).collect();
                    truncated = true;
                }
                if !status.is_success() {
                    return ToolResult::err(format!("HTTP {status}\n{text}"));
                }
                let note = if truncated { format!("\n… truncated at {max_chars} chars") } else { String::new() };
                ToolResult::ok(format!("URL: {final_url}\n\n{text}{note}"))
            }
            Err(e) => ToolResult::err(format!("fetch failed: {e}")),
        }
    }
}

pub struct WebSearchTool;

#[async_trait::async_trait]
impl Tool for WebSearchTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "web_search".into(),
            description: "Search the web for current information; returns result titles and URLs.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "Search query"},
                    "limit": {"type": "integer", "description": "Max results (default 6, max 10)"}
                },
                "required": ["query"]
            }),
        }
    }
    async fn execute(&self, args: &Value, _ctx: &ToolContext) -> ToolResult {
        let Some(query) = arg_str(args, "query") else { return ToolResult::err("missing query") };
        let query = query.trim();
        if query.is_empty() {
            return ToolResult::err("empty query");
        }
        let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(6).clamp(1, 10) as usize;
        let url = format!("https://html.duckduckgo.com/html/?q={}", encode_query(query));
        match client().get(&url).send().await {
            Ok(resp) if resp.status().is_success() => match resp.text().await {
                Ok(html) => {
                    let results = parse_ddg(&html, limit);
                    if results.is_empty() {
                        return ToolResult::ok(format!("No results found for: {query}"));
                    }
                    let mut out = format!("Search results for: {query}\n");
                    for (i, (title, url)) in results.into_iter().enumerate() {
                        out.push_str(&format!("\n{}. {}\n   {}", i + 1, title, url));
                    }
                    ToolResult::ok(out)
                }
                Err(e) => ToolResult::err(format!("search body failed: {e}")),
            },
            Ok(resp) => ToolResult::err(format!("search HTTP {}", resp.status())),
            Err(e) => ToolResult::err(format!("search failed: {e}")),
        }
    }
}

pub struct WebDownloadTool;

#[async_trait::async_trait]
impl Tool for WebDownloadTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "web_download".into(),
            description: "Download a URL to a local file (binary-safe). Returns the saved path, size, and content type.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "url": {"type": "string", "description": "http(s) URL to download"},
                    "path": {"type": "string", "description": "Destination file path (relative to cwd or absolute)"},
                    "max_bytes": {"type": "integer", "description": "Max bytes to download (default 52428800 = 50MB, max 209715200 = 200MB)"}
                },
                "required": ["url", "path"]
            }),
        }
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(url) = arg_str(args, "url") else {
            return ToolResult::err("missing url");
        };
        let Some(path_raw) = arg_str(args, "path") else {
            return ToolResult::err("missing path");
        };
        let url = url.trim();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return ToolResult::err("url must start with http:// or https://");
        }
        let max_bytes = args
            .get("max_bytes")
            .and_then(Value::as_u64)
            .unwrap_or(50 * 1024 * 1024)
            .clamp(1024, 200 * 1024 * 1024) as usize;
        let dest = crate::resolve(&ctx.cwd, path_raw.trim());
        if let Some(parent) = dest.parent() {
            if !parent.as_os_str().is_empty() {
                if let Err(e) = tokio::fs::create_dir_all(parent).await {
                    return ToolResult::err(format!("create parent dir failed: {e}"));
                }
            }
        }
        match client().get(url).send().await {
            Ok(resp) => {
                let status = resp.status();
                let final_url = resp.url().to_string();
                let content_type = resp
                    .headers()
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                if !status.is_success() {
                    let body = resp.text().await.unwrap_or_default();
                    let preview: String = body.chars().take(500).collect();
                    return ToolResult::err(format!("HTTP {status}\n{preview}"));
                }
                let bytes = match resp.bytes().await {
                    Ok(b) => b,
                    Err(e) => return ToolResult::err(format!("read body failed: {e}")),
                };
                if bytes.len() > max_bytes {
                    return ToolResult::err(format!(
                        "download too large: {} bytes (limit {max_bytes}). Increase max_bytes if intended.",
                        bytes.len()
                    ));
                }
                if let Err(e) = tokio::fs::write(&dest, &bytes).await {
                    return ToolResult::err(format!("write file failed: {e}"));
                }
                ToolResult::ok(format!(
                    "Downloaded {}\nSaved to: {}\nBytes: {}\nContent-Type: {}",
                    final_url,
                    dest.display(),
                    bytes.len(),
                    if content_type.is_empty() { "(unknown)" } else { &content_type }
                ))
            }
            Err(e) => ToolResult::err(format!("download failed: {e}")),
        }
    }
}

pub struct HttpRequestTool;

#[async_trait::async_trait]
impl Tool for HttpRequestTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "http_request".into(),
            description: "Make an HTTP request for API debugging. Supports method, headers, JSON or text body, timeout, and returns status/headers/body (text).".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "url": {"type": "string", "description": "http(s) URL"},
                    "method": {"type": "string", "description": "HTTP method (default GET)"},
                    "headers": {"type": "object", "description": "Request headers as key/value strings"},
                    "json": {"description": "JSON body (sets Content-Type to application/json unless overridden)"},
                    "body": {"type": "string", "description": "Raw text body (ignored if json is provided)"},
                    "timeout_secs": {"type": "integer", "description": "Timeout seconds (default 20, max 120)"},
                    "max_chars": {"type": "integer", "description": "Max response body chars (default 12000, max 40000)"}
                },
                "required": ["url"]
            }),
        }
    }
    async fn execute(&self, args: &Value, _ctx: &ToolContext) -> ToolResult {
        let Some(url) = arg_str(args, "url") else {
            return ToolResult::err("missing url");
        };
        let url = url.trim();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return ToolResult::err("url must start with http:// or https://");
        }
        let method = arg_str(args, "method").unwrap_or_else(|| "GET".to_string());
        let method = method.trim().to_uppercase();
        let allowed = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
        if !allowed.contains(&method.as_str()) {
            return ToolResult::err(format!("unsupported method: {method}"));
        }
        let timeout_secs = args
            .get("timeout_secs")
            .and_then(Value::as_u64)
            .unwrap_or(20)
            .clamp(1, 120);
        let max_chars = args
            .get("max_chars")
            .and_then(Value::as_u64)
            .unwrap_or(12000)
            .clamp(1000, 40000) as usize;

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(timeout_secs))
            .user_agent("Mozilla/5.0 (X11; Linux x86_64) Rambo/0.1")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let mut req = client.request(method.parse().unwrap_or(reqwest::Method::GET), url);

        if let Some(json_body) = args.get("json") {
            if !json_body.is_null() {
                req = req.json(json_body);
            }
        } else if let Some(body) = arg_str(args, "body") {
            req = req.body(body);
        }

        if let Some(headers) = args.get("headers").and_then(Value::as_object) {
            for (k, v) in headers {
                let val = match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                req = req.header(k.as_str(), val);
            }
        }

        match req.send().await {
            Ok(resp) => {
                let status = resp.status();
                let final_url = resp.url().to_string();
                let mut headers_out = String::new();
                for (name, value) in resp.headers().iter() {
                    let v = value.to_str().unwrap_or("<binary>");
                    headers_out.push_str(&format!("{}: {}\n", name.as_str(), v));
                }
                let body = match resp.text().await {
                    Ok(t) => t,
                    Err(e) => return ToolResult::err(format!("read body failed: {e}")),
                };
                let mut body_out = body;
                let mut truncated = false;
                if body_out.chars().count() > max_chars {
                    body_out = body_out.chars().take(max_chars).collect();
                    truncated = true;
                }
                let mut out = format!("HTTP {}\nURL: {}\n\n--- headers ---\n{}", status, final_url, headers_out);
                out.push_str("\n--- body ---\n");
                out.push_str(&body_out);
                if truncated {
                    out.push_str(&format!("\n… truncated at {max_chars} chars"));
                }
                ToolResult::ok(out)
            }
            Err(e) => ToolResult::err(format!("request failed: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_html_to_text() {
        let t = html_to_text("<html><style>x{}</style><body><h1>Hi</h1><p>A &amp; B</p></body></html>");
        assert_eq!(t, "Hi\nA & B");
    }

    #[test]
    fn parses_ddg_results_and_uddg_links() {
        let html = r#"<a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.com%2Fa%3Fb%3D1&amp;rut=x">Example <b>A</b></a>
<a class="result__a" href="https://rust-lang.org/">Rust</a>"#;
        let r = parse_ddg(html, 5);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].0, "Example A");
        assert_eq!(r[0].1, "https://example.com/a?b=1");
        assert_eq!(r[1].1, "https://rust-lang.org/");
    }

    #[test]
    fn encodes_query() {
        assert_eq!(encode_query("rust lang"), "rust+lang");
    }
}
