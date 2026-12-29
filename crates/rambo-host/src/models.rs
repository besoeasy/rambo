//! Cached model catalogs per provider base URL (`~/.rambo/models.json`),
//! refreshed by `GET {base_url}/models` (OpenAI-compatible discovery).
//! Keeps the model picker usable offline and across launches.

use rambo_ai::{ModelInfo, Provider};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ModelsCache {
    /// base_url -> discovered models (ids sorted).
    #[serde(default)]
    pub providers: BTreeMap<String, Vec<ModelInfo>>,
}

fn cache_path(rambo_home: &Path) -> std::path::PathBuf {
    rambo_home.join("models.json")
}

pub fn load_models_cache(rambo_home: &Path) -> ModelsCache {
    fs::read_to_string(cache_path(rambo_home))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_models_cache(rambo_home: &Path, cache: &ModelsCache) -> io::Result<()> {
    fs::create_dir_all(rambo_home)?;
    fs::write(cache_path(rambo_home), serde_json::to_string_pretty(cache).unwrap())
}

pub fn cached_models(cache: &ModelsCache, base_url: &str) -> Vec<String> {
    cache
        .providers
        .get(base_url)
        .map(|list| list.iter().map(|m| m.id.clone()).collect())
        .unwrap_or_default()
}

/// Fetch `{base_url}/models`, update cache, and fall back to cached models.
pub async fn discover_models(rambo_home: &Path, base_url: &str, api_key: Option<&str>) -> Vec<String> {
    let provider = rambo_ai::OpenAiProvider::new(base_url, api_key.map(str::to_string));
    let live = match tokio::time::timeout(
        std::time::Duration::from_secs(8),
        provider.list_models(),
    )
    .await
    {
        Ok(Ok(list)) => list.into_iter().map(|m| m.id).collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    let mut cache = load_models_cache(rambo_home);
    if !live.is_empty() {
        store_models(&mut cache, base_url, &live);
        let _ = save_models_cache(rambo_home, &cache);
    }
    cached_models(&cache, base_url)
}

pub fn store_models(cache: &mut ModelsCache, base_url: &str, ids: &[String]) {
    let mut models: Vec<ModelInfo> = ids
        .iter()
        .filter(|id| !id.trim().is_empty())
        .map(|id| ModelInfo { id: id.clone() })
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    models.dedup_by(|a, b| a.id == b.id);
    cache.providers.insert(base_url.to_string(), models);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_roundtrip_per_provider() {
        let home = std::env::temp_dir().join(format!("rambo-models-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let mut cache = load_models_cache(&home);
        store_models(&mut cache, "http://a/v1", &["zeta".into(), "alpha".into(), "alpha".into()]);
        save_models_cache(&home, &cache).unwrap();
        let loaded = load_models_cache(&home);
        assert_eq!(cached_models(&loaded, "http://a/v1"), vec!["alpha", "zeta"]);
        assert!(cached_models(&loaded, "http://b/v1").is_empty());
        let _ = fs::remove_dir_all(&home);
    }
}
