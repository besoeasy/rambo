use super::{client, collapse_ws, decode_entities, encode_query, normalize_href};
use crate::util::arg_str;
use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use regex::Regex;
use serde_json::{Value, json};
use std::path::Path;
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

#[derive(Clone, Debug, Default)]
struct SearchConfig {
    provider: Option<String>,
    searxng_url: Option<String>,
    brave_api_key: Option<String>,
    serper_api_key: Option<String>,
}

fn load_settings_config(rambo_home: &Path) -> SearchConfig {
    let path = rambo_home.join("settings.json");
    let Ok(s) = std::fs::read_to_string(path) else { return SearchConfig::default(); };
    let Ok(v) = serde_json::from_str::<Value>(&s) else { return SearchConfig::default(); };
    let ws = v.get("web_search").cloned().unwrap_or(Value::Null);
    let get = |k: &str| ws.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(|s| s.to_string());
    SearchConfig {
        provider: get("provider"),
        searxng_url: get("searxng_url"),
        brave_api_key: get("brave_api_key"),
        serper_api_key: get("serper_api_key"),
    }
}

fn env_or(v: Option<String>, env_name: &str) -> Option<String> {
    v.or_else(|| std::env::var(env_name).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()))
}

fn resolve_config(ctx: &ToolContext) -> SearchConfig {
    let s = load_settings_config(&ctx.rambo_home);
    SearchConfig {
        provider: env_or(s.provider, "RAMBO_WEB_SEARCH_PROVIDER"),
        searxng_url: env_or(s.searxng_url, "RAMBO_WEB_SEARCH_URL"),
        brave_api_key: env_or(s.brave_api_key, "RAMBO_WEB_SEARCH_API_KEY").or_else(|| std::env::var("BRAVE_API_KEY").ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())),
        serper_api_key: env_or(s.serper_api_key, "RAMBO_WEB_SEARCH_API_KEY").or_else(|| std::env::var("SERPER_API_KEY").ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())),
    }
}

fn resolve_provider(arg: Option<String>, cfg: &SearchConfig) -> Result<Provider, String> {
    let name = arg.or_else(|| cfg.provider.clone()).unwrap_or_else(|| "auto".to_string());
    Provider::from_name(&name).ok_or_else(|| format!("unknown provider: {name} (use auto, duckduckgo, searxng, brave, serper)"))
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
        if title.is_empty() || url.is_empty() || out.iter().any(|(_, u)| u == &url) { continue; }
        out.push((title, url));
        if out.len() >= limit { break; }
    }
    out
}

async fn search_ddg(query: &str, limit: usize) -> Result<Vec<(String, String)>, String> {
    let url = format!("https://html.duckduckgo.com/html/?q={}", encode_query(query));
    let resp = client().get(&url).send().await.map_err(|e| format!("search failed: {e}"))?;
    if !resp.status().is_success() { return Err(format!("search HTTP {}", resp.status())); }
    let html = resp.text().await.map_err(|e| format!("search body failed: {e}"))?;
    Ok(parse_ddg(&html, limit))
}

fn pick_url(v: &Value) -> Option<String> {
    for k in ["url", "link", "href"] {
        if let Some(s) = v.get(k).and_then(Value::as_str) {
            let s = s.trim();
            if s.starts_with("http://") || s.starts_with("https://") { return Some(s.to_string()); }
        }
    }
    None
}
fn pick_title(v: &Value) -> Option<String> {
    for k in ["title", "name"] {
        if let Some(s) = v.get(k).and_then(Value::as_str) {
            let s = collapse_ws(s);
            if !s.is_empty() { return Some(s); }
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

async fn search_searxng(query: &str, limit: usize, cfg: &SearchConfig) -> Result<Vec<(String, String)>, String> {
    let base = cfg.searxng_url.clone().ok_or_else(|| "SearxNG URL not configured (set in /setting or RAMBO_WEB_SEARCH_URL)".to_string())?;
    let base = base.trim().trim_end_matches('/').to_string();
    let url = format!("{}/search?q={}&format=json&categories=general", base, encode_query(query));
    let resp = client().get(&url).send().await.map_err(|e| format!("searxng request failed: {e}"))?;
    if !resp.status().is_success() { return Err(format!("searxng HTTP {}", resp.status())); }
    let v: Value = resp.json().await.map_err(|e| format!("searxng JSON parse failed: {e}"))?;
    let arr = v.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
    Ok(results_from_array(&arr, limit))
}

async fn search_brave(query: &str, limit: usize, cfg: &SearchConfig) -> Result<Vec<(String, String)>, String> {
    let key = cfg.brave_api_key.clone().ok_or_else(|| "Brave API key not configured (set in /setting)".to_string())?;
    let url = format!("https://api.search.brave.com/res/v1/web/search?q={}&count={}", encode_query(query), limit.clamp(1, 10));
    let resp = client().get(&url).header("X-Subscription-Token", key).header("Accept", "application/json")
        .send().await.map_err(|e| format!("brave request failed: {e}"))?;
    if !resp.status().is_success() { return Err(format!("brave HTTP {}", resp.status())); }
    let v: Value = resp.json().await.map_err(|e| format!("brave JSON parse failed: {e}"))?;
    let arr = v.get("web").and_then(|w| w.get("results")).and_then(Value::as_array).cloned().unwrap_or_default();
    Ok(results_from_array(&arr, limit))
}

async fn search_serper(query: &str, limit: usize, cfg: &SearchConfig) -> Result<Vec<(String, String)>, String> {
    let key = cfg.serper_api_key.clone().ok_or_else(|| "Serper API key not configured (set in /setting)".to_string())?;
    let resp = reqwest::Client::builder().timeout(Duration::from_secs(20)).user_agent("Rambo/0.1").build().unwrap_or_else(|_| reqwest::Client::new())
        .post("https://google.serper.dev/search")
        .header("X-API-KEY", key)
        .header("Content-Type", "application/json")
        .json(&json!({"q": query, "num": limit.clamp(1, 10)}))
        .send().await.map_err(|e| format!("serper request failed: {e}"))?;
    if !resp.status().is_success() { return Err(format!("serper HTTP {}", resp.status())); }
    let v: Value = resp.json().await.map_err(|e| format!("serper JSON parse failed: {e}"))?;
    let arr = v.get("organic").and_then(Value::as_array).cloned().unwrap_or_default();
    Ok(results_from_array(&arr, limit))
}

fn merge_results(groups: Vec<(Provider, Vec<(String, String)>)>, limit: usize) -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = Vec::new();
    let mut iters: Vec<(Provider, std::vec::IntoIter<(String, String)>)> = groups.into_iter().map(|(p, v)| (p, v.into_iter())).collect();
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

async fn search_auto(query: &str, limit: usize, cfg: &SearchConfig) -> Result<(Vec<(String, String, String)>, Vec<String>), String> {
    let mut tasks = Vec::new();
    let q = query.to_string();
    tasks.push((Provider::DuckDuckGo, tokio::spawn({ let q = q.clone(); async move { search_ddg(&q, limit).await } })));
    if cfg.searxng_url.is_some() {
        let cfg2 = cfg.clone();
        tasks.push((Provider::Searxng, tokio::spawn({ let q = q.clone(); async move { search_searxng(&q, limit, &cfg2).await } })));
    }
    if cfg.brave_api_key.is_some() {
        let cfg2 = cfg.clone();
        tasks.push((Provider::Brave, tokio::spawn({ let q = q.clone(); async move { search_brave(&q, limit, &cfg2).await } })));
    }
    if cfg.serper_api_key.is_some() {
        let cfg2 = cfg.clone();
        tasks.push((Provider::Serper, tokio::spawn({ let q = q.clone(); async move { search_serper(&q, limit, &cfg2).await } })));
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
        if errors.is_empty() { return Err("no results".into()); }
        return Err(errors.join(" | "));
    }
    Ok((merged, errors))
}

fn format_results(query: &str, provider: Provider, results: Vec<(String, String)>, note: Option<&str>) -> String {
    if results.is_empty() { return format!("No results found for: {query} (provider: {})", provider.as_str()); }
    let mut out = format!("Search results for: {query}\nProvider: {}", provider.as_str());
    if let Some(n) = note { out.push_str(&format!("\nNote: {n}")); }
    for (i, (title, url)) in results.into_iter().enumerate() {
        out.push_str(&format!("\n\n{}. {}\n   {}", i + 1, title, url));
    }
    out
}

fn format_auto_results(query: &str, results: Vec<(String, String, String)>, errors: &[String]) -> String {
    if results.is_empty() { return format!("No results found for: {query} (provider: auto)"); }
    let mut out = format!("Search results for: {query}\nProvider: auto (parallel)");
    if !errors.is_empty() { out.push_str(&format!("\nNotes: {}", errors.join(" | "))); }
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
            description: "Search the web. provider=auto (default) runs free/available providers in parallel and dedupes (DuckDuckGo always; SearxNG if configured; Brave/Serper if API key configured). Configure via /setting or env RAMBO_WEB_SEARCH_PROVIDER/URL/API_KEY.".into(),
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

    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(query) = arg_str(args, "query") else { return ToolResult::err("missing query") };
        let query = query.trim();
        if query.is_empty() { return ToolResult::err("empty query"); }
        let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(6).clamp(1, 10) as usize;
        let cfg = resolve_config(ctx);
        let provider = match resolve_provider(arg_str(args, "provider"), &cfg) {
            Ok(p) => p,
            Err(e) => return ToolResult::err(e),
        };

        if provider == Provider::Auto {
            return match search_auto(query, limit, &cfg).await {
                Ok((results, errors)) => ToolResult::ok(format_auto_results(query, results, &errors)),
                Err(e) => ToolResult::err(e),
            };
        }

        let result = match provider {
            Provider::DuckDuckGo => search_ddg(query, limit).await,
            Provider::Searxng => search_searxng(query, limit, &cfg).await,
            Provider::Brave => search_brave(query, limit, &cfg).await,
            Provider::Serper => search_serper(query, limit, &cfg).await,
            Provider::Auto => unreachable!(),
        };
        match result {
            Ok(results) => ToolResult::ok(format_results(query, provider, results, None)),
            Err(e) => {
                if provider != Provider::DuckDuckGo {
                    match search_ddg(query, limit).await {
                        Ok(results) => ToolResult::ok(format_results(query, Provider::DuckDuckGo, results, Some(&format!("{} failed ({e}); fell back to DuckDuckGo", provider.as_str())))),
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
