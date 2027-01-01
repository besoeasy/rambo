use super::{client, collapse_ws, decode_entities, encode_query, normalize_href};
use crate::util::arg_str;
use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use regex::Regex;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Provider {
    Auto,
    DuckDuckGo,
    Searxng,
    Brave,
    Serper,
}

impl Provider {
    fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Some(Self::Auto),
            "duckduckgo" | "ddg" => Some(Self::DuckDuckGo),
            "searxng" => Some(Self::Searxng),
            "brave" => Some(Self::Brave),
            "serper" => Some(Self::Serper),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::DuckDuckGo => "duckduckgo",
            Self::Searxng => "searxng",
            Self::Brave => "brave",
            Self::Serper => "serper",
        }
    }
}

fn env_provider() -> Provider {
    std::env::var("RAMBO_WEB_SEARCH_PROVIDER")
        .ok()
        .and_then(|v| Provider::from_name(&v))
        .unwrap_or(Provider::Auto)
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

async fn search_ddg(query: &str, limit: usize) -> Result<Vec<(String, String)>, String> {
    let url = format!("https://html.duckduckgo.com/html/?q={}", encode_query(query));
    let resp = client().get(&url).send().await.map_err(|e| format!("search failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("search HTTP {}", resp.status()));
    }
    let html = resp.text().await.map_err(|e| format!("search body failed: {e}"))?;
    Ok(parse_ddg(&html, limit))
}

fn pick_url(v: &Value) -> Option<String> {
    for k in ["url", "link", "href"] {
        if let Some(s) = v.get(k).and_then(Value::as_str) {
            let s = s.trim();
            if s.starts_with("http://") || s.starts_with("https://") {
                return Some(s.to_string());
            }
        }
    }
    None
}

fn pick_title(v: &Value) -> Option<String> {
    for k in ["title", "name"] {
        if let Some(s) = v.get(k).and_then(Value::as_str) {
            let s = collapse_ws(s);
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    None
}

fn results_from_array(arr: &[Value], limit: usize) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for item in arr {
        let (Some(title), Some(url)) = (pick_title(item), pick_url(item)) else { continue };
        if out.iter().any(|(_, u)| u == &url) { continue; }
        out.push((title, url));
        if out.len() >= limit { break; }
    }
    out
}

async fn search_searxng(query: &str, limit: usize) -> Result<Vec<(String, String)>, String> {
    let base = std::env::var("RAMBO_WEB_SEARCH_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "RAMBO_WEB_SEARCH_URL is required for searxng provider".to_string())?;
    let url = format!("{}/search?q={}&format=json&categories=general", base, encode_query(query));
    let resp = client().get(&url).send().await.map_err(|e| format!("searxng request failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("searxng HTTP {}", resp.status()));
    }
    let v: Value = resp.json().await.map_err(|e| format!("searxng JSON parse failed: {e}"))?;
    let arr = v.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
    Ok(results_from_array(&arr, limit))
}

async fn search_brave(query: &str, limit: usize) -> Result<Vec<(String, String)>, String> {
    let key = std::env::var("RAMBO_WEB_SEARCH_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "RAMBO_WEB_SEARCH_API_KEY is required for brave provider".to_string())?;
    let url = format!(
        "https://api.search.brave.com/res/v1/web/search?q={}&count={}",
        encode_query(query),
        limit.clamp(1, 10)
    );
    let resp = client()
        .get(&url)
        .header("X-Subscription-Token", key)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| format!("brave request failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("brave HTTP {}", resp.status()));
    }
    let v: Value = resp.json().await.map_err(|e| format!("brave JSON parse failed: {e}"))?;
    let arr = v
        .get("web")
        .and_then(|w| w.get("results"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(results_from_array(&arr, limit))
}

async fn search_serper(query: &str, limit: usize) -> Result<Vec<(String, String)>, String> {
    let key = std::env::var("RAMBO_WEB_SEARCH_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "RAMBO_WEB_SEARCH_API_KEY is required for serper provider".to_string())?;
    let resp = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent("Rambo/0.1")
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
        .post("https://google.serper.dev/search")
        .header("X-API-KEY", key)
        .header("Content-Type", "application/json")
        .json(&json!({"q": query, "num": limit.clamp(1, 10)}))
        .send()
        .await
        .map_err(|e| format!("serper request failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("serper HTTP {}", resp.status()));
    }
    let v: Value = resp.json().await.map_err(|e| format!("serper JSON parse failed: {e}"))?;
    let arr = v.get("organic").and_then(Value::as_array).cloned().unwrap_or_default();
    Ok(results_from_array(&arr, limit))
}

fn has_searxng() -> bool {
    std::env::var("RAMBO_WEB_SEARCH_URL").ok().map(|s| !s.trim().is_empty()).unwrap_or(false)
}
fn has_api_key() -> bool {
    std::env::var("RAMBO_WEB_SEARCH_API_KEY").ok().map(|s| !s.trim().is_empty()).unwrap_or(false)
}

fn merge_results(groups: Vec<(Provider, Vec<(String, String)>)>, limit: usize) -> Vec<(String, String, String)> {
    // Round-robin merge to balance providers, dedupe by URL.
    let mut out: Vec<(String, String, String)> = Vec::new();
    let mut iters: Vec<(Provider, std::vec::IntoIter<(String, String)>)> =
        groups.into_iter().map(|(p, v)| (p, v.into_iter())).collect();
    loop {
        let mut added = false;
        for (p, it) in iters.iter_mut() {
            while let Some((title, url)) = it.next() {
                if out.iter().any(|(_, u, _)| u == &url) { continue; }
                out.push((title, url, p.as_str().to_string()));
                added = true;
                break;
            }
            if out.len() >= limit { return out; }
        }
        if !added { break; }
    }
    out
}

async fn search_auto(query: &str, limit: usize) -> Result<(Vec<(String, String, String)>, Vec<String>), String> {
    let mut tasks = Vec::new();
    // Always include free DDG.
    tasks.push((Provider::DuckDuckGo, tokio::spawn({
        let q = query.to_string();
        async move { search_ddg(&q, limit).await }
    })));
    // Free if configured: SearxNG instance.
    if has_searxng() {
        tasks.push((Provider::Searxng, tokio::spawn({
            let q = query.to_string();
            async move { search_searxng(&q, limit).await }
        })));
    }
    // Keyed providers only when configured.
    if has_api_key() {
        tasks.push((Provider::Brave, tokio::spawn({
            let q = query.to_string();
            async move { search_brave(&q, limit).await }
        })));
        tasks.push((Provider::Serper, tokio::spawn({
            let q = query.to_string();
            async move { search_serper(&q, limit).await }
        })));
    }

    let mut groups = Vec::new();
    let mut errors = Vec::new();
    for (provider, handle) in tasks {
        match handle.await {
            Ok(Ok(results)) if !results.is_empty() => groups.push((provider, results)),
            Ok(Ok(_)) => errors.push(format!("{}: no results", provider.as_str())),
            Ok(Err(e)) => errors.push(format!("{}: {e}", provider.as_str())),
            Err(e) => errors.push(format!("{}: task failed: {e}", provider.as_str())),
        }
    }
    let merged = merge_results(groups, limit);
    if merged.is_empty() {
        if errors.is_empty() {
            return Err("no results".into());
        }
        return Err(errors.join(" | "));
    }
    Ok((merged, errors))
}

async fn search_with_provider(provider: Provider, query: &str, limit: usize) -> Result<Vec<(String, String)>, String> {
    match provider {
        Provider::Auto => {
            let (merged, _errs) = search_auto(query, limit).await?;
            Ok(merged.into_iter().map(|(t, u, _)| (t, u)).collect())
        }
        Provider::DuckDuckGo => search_ddg(query, limit).await,
        Provider::Searxng => search_searxng(query, limit).await,
        Provider::Brave => search_brave(query, limit).await,
        Provider::Serper => search_serper(query, limit).await,
    }
}

fn format_results(query: &str, provider: Provider, results: Vec<(String, String)>, note: Option<&str>) -> String {
    if results.is_empty() {
        return format!("No results found for: {query} (provider: {})", provider.as_str());
    }
    let mut out = format!("Search results for: {query}\nProvider: {}", provider.as_str());
    if let Some(n) = note { out.push_str(&format!("\nNote: {n}")); }
    for (i, (title, url)) in results.into_iter().enumerate() {
        out.push_str(&format!("\n\n{}. {}\n   {}", i + 1, title, url));
    }
    out
}

fn format_auto_results(query: &str, results: Vec<(String, String, String)>, errors: &[String]) -> String {
    if results.is_empty() {
        return format!("No results found for: {query} (provider: auto)");
    }
    let mut out = format!("Search results for: {query}\nProvider: auto (parallel)");
    if !errors.is_empty() {
        out.push_str(&format!("\nNotes: {}", errors.join(" | ")));
    }
    for (i, (title, url, src)) in results.into_iter().enumerate() {
        out.push_str(&format!("\n\n{}. {}\n   {}\n   source: {}", i + 1, title, url, src));
    }
    out
}

pub struct WebSearchTool;

#[async_trait::async_trait]
impl Tool for WebSearchTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "web_search".into(),
            description: "Search the web. provider=auto (default) runs free/available providers in parallel and dedupes (DuckDuckGo always; SearxNG if RAMBO_WEB_SEARCH_URL set; Brave/Serper if RAMBO_WEB_SEARCH_API_KEY set). Configure via RAMBO_WEB_SEARCH_PROVIDER/URL/API_KEY or provider arg. Falls back to DuckDuckGo on provider failure.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "Search query"},
                    "limit": {"type": "integer", "description": "Max results (default 6, max 10)"},
                    "provider": {"type": "string", "description": "Optional override: auto, duckduckgo, searxng, brave, serper"}
                },
                "required": ["query"]
            }),
        }
    }

    async fn execute(&self, args: &Value, _ctx: &ToolContext) -> ToolResult {
        let Some(query) = arg_str(args, "query") else { return ToolResult::err("missing query") };
        let query = query.trim();
        if query.is_empty() { return ToolResult::err("empty query"); }
        let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(6).clamp(1, 10) as usize;
        let provider = if let Some(p) = arg_str(args, "provider") {
            match Provider::from_name(&p) {
                Some(v) => v,
                None => return ToolResult::err(format!("unknown provider: {p} (use auto, duckduckgo, searxng, brave, serper)")),
            }
        } else {
            env_provider()
        };

        if provider == Provider::Auto {
            return match search_auto(query, limit).await {
                Ok((results, errors)) => ToolResult::ok(format_auto_results(query, results, &errors)),
                Err(e) => ToolResult::err(e),
            };
        }

        match search_with_provider(provider, query, limit).await {
            Ok(results) => ToolResult::ok(format_results(query, provider, results, None)),
            Err(e) => {
                if provider != Provider::DuckDuckGo {
                    match search_ddg(query, limit).await {
                        Ok(results) => ToolResult::ok(format_results(
                            query,
                            Provider::DuckDuckGo,
                            results,
                            Some(&format!("{} failed ({e}); fell back to DuckDuckGo", provider.as_str())),
                        )),
                        Err(ddg_err) => ToolResult::err(format!("{e}; DDG fallback also failed: {ddg_err}")),
                    }
                } else {
                    ToolResult::err(e)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn merges_and_dedupes_auto_results() {
        let groups = vec![
            (Provider::DuckDuckGo, vec![("A".into(), "https://a.com".into()), ("B".into(), "https://b.com".into())]),
            (Provider::Searxng, vec![("A2".into(), "https://a.com".into()), ("C".into(), "https://c.com".into())]),
        ];
        let merged = merge_results(groups, 10);
        let urls: Vec<_> = merged.iter().map(|(_, u, _)| u.as_str()).collect();
        assert_eq!(urls, vec!["https://a.com", "https://c.com", "https://b.com"]);
        assert_eq!(merged[0].2, "duckduckgo");
        assert_eq!(merged[1].2, "searxng");
    }
}
