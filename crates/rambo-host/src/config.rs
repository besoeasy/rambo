use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// `~/.rambo` (override with RAMBO_HOME).
#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
}

impl Default for Paths {
    fn default() -> Self {
        let root = std::env::var_os("RAMBO_HOME")
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|h| h.join(".rambo")))
            .unwrap_or_else(|| PathBuf::from("/tmp/.rambo"));
        Self { root }
    }
}

impl Paths {
    pub fn with_root(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
    pub fn settings_file(&self) -> PathBuf {
        self.root.join("settings.json")
    }
    pub fn auth_file(&self) -> PathBuf {
        self.root.join("auth.json")
    }
    pub fn trust_file(&self) -> PathBuf {
        self.root.join("trust.json")
    }
    pub fn sessions_dir(&self) -> PathBuf {
        self.root.join("sessions")
    }
    pub fn skills_dir(&self) -> PathBuf {
        self.root.join("skills")
    }
    pub fn plugins_dir(&self) -> PathBuf {
        self.root.join("plugins")
    }
    pub fn prompts_dir(&self) -> PathBuf {
        self.root.join("prompts")
    }
    pub fn tools_bin_dir(&self) -> PathBuf {
        self.root.join("tools").join("bin")
    }
    pub fn cache_dir(&self) -> PathBuf {
        self.root.join("cache")
    }
    pub fn audit_file(&self) -> PathBuf {
        self.root.join("audit.jsonl")
    }
}

/// One OpenAI-compatible endpoint in the fallback chain. Higher priority
/// (1–1000) is tried first; equal priorities keep config order.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ProviderConfig {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(default)]
    pub model: String,
    #[serde(default = "default_priority")]
    pub priority: u16,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

fn default_priority() -> u16 { 100 }
fn default_enabled() -> bool { true }

impl ProviderConfig {
    pub fn effective_priority(&self) -> u16 {
        self.priority.clamp(1, 1000)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelRole {
    Smart,
    Balanced,
    Small,
}

impl ModelRole {
    pub fn all() -> [ModelRole; 3] {
        [ModelRole::Smart, ModelRole::Balanced, ModelRole::Small]
    }
    pub fn index(self) -> usize {
        match self {
            ModelRole::Smart => 0,
            ModelRole::Balanced => 1,
            ModelRole::Small => 2,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            ModelRole::Smart => "smart",
            ModelRole::Balanced => "balanced",
            ModelRole::Small => "small",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            ModelRole::Smart => "Smart",
            ModelRole::Balanced => "Balanced",
            ModelRole::Small => "Small",
        }
    }
    pub fn description(self) -> &'static str {
        match self {
            ModelRole::Smart => "complex coding, debugging, planning",
            ModelRole::Balanced => "default day-to-day tasks",
            ModelRole::Small => "simple questions and quick tasks",
        }
    }
}

/// Model chosen for a role, plus optional metadata used by the harness.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct RoleModel {
    /// Provider name from Settings.providers; None means active provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_size: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ModelRoles {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smart: Option<RoleModel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balanced: Option<RoleModel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub small: Option<RoleModel>,
}

impl ModelRoles {
    pub fn get(&self, role: ModelRole) -> Option<&RoleModel> {
        match role {
            ModelRole::Smart => self.smart.as_ref(),
            ModelRole::Balanced => self.balanced.as_ref(),
            ModelRole::Small => self.small.as_ref(),
        }
    }
    pub fn set(&mut self, role: ModelRole, value: Option<RoleModel>) {
        match role {
            ModelRole::Smart => self.smart = value,
            ModelRole::Balanced => self.balanced = value,
            ModelRole::Small => self.small = value,
        }
    }
    pub fn any(&self) -> bool {
        [self.smart.as_ref(), self.balanced.as_ref(), self.small.as_ref()]
            .into_iter()
            .flatten()
            .any(|r| !r.model.trim().is_empty())
    }
}

/// Resolved model + provider for a turn.
#[derive(Clone, Debug)]
pub struct ResolvedModel {
    pub provider: ProviderConfig,
    pub role: Option<ModelRole>,
    pub model: String,
    pub context_size: Option<u32>,
    pub features: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct WebSearchSettings {
    /// auto, duckduckgo, searxng, brave, serper
    #[serde(default)]
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub searxng_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brave_api_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serper_api_key: Option<String>,
}

impl WebSearchSettings {
    pub fn provider_or_auto(&self) -> &str {
        let p = self.provider.trim();
        if p.is_empty() { "auto" } else { p }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "default_model")]
    pub model: String,
    #[serde(default = "default_base_url")]
    pub base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(default)]
    pub permissions: Vec<crate::permissions::PermissionRule>,
    /// When true, ask-level permission prompts are approved automatically.
    #[serde(default)]
    pub auto_approve: bool,
    /// Ordered provider/model endpoints.
    #[serde(default)]
    pub providers: Vec<ProviderConfig>,
    /// Smart / balanced / small model roles selected via `/model`.
    #[serde(default)]
    pub roles: ModelRoles,
    #[serde(default = "default_project")]
    pub default_project: String,
    #[serde(default)]
    pub enable_bundled_path: bool,
    /// Web search provider configuration.
    #[serde(default)]
    pub web_search: WebSearchSettings,
}

fn default_model() -> String {
    "gpt-4o-mini".into()
}

fn default_base_url() -> String {
    "https://api.openai.com/v1".into()
}

fn default_project() -> String {
    crate::default_project().to_string_lossy().into_owned()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            model: default_model(),
            base_url: default_base_url(),
            api_key: None,
            max_tokens: None,
            permissions: Vec::new(),
            auto_approve: false,
            providers: Vec::new(),
            roles: ModelRoles::default(),
            default_project: default_project(),
            enable_bundled_path: true,
            web_search: WebSearchSettings::default(),
        }
    }
}

impl Settings {
    pub fn load(paths: &Paths) -> Self {
        let file = paths.settings_file();
        let Ok(s) = fs::read_to_string(&file) else {
            return Self::default();
        };
        serde_json::from_str(&s).unwrap_or_default()
    }

    /// Whether a provider has been explicitly configured.
    pub fn has_provider(&self) -> bool {
        self.providers
            .iter()
            .any(|p| p.enabled && !p.base_url.trim().is_empty())
    }

    /// Enabled providers sorted highest priority first.
    pub fn provider_chain(&self, _paths: &Paths) -> Vec<ProviderConfig> {
        let mut list: Vec<ProviderConfig> = self
            .providers
            .iter()
            .filter(|p| p.enabled && !p.base_url.trim().is_empty() && !p.model.trim().is_empty())
            .cloned()
            .collect();
        for (i, p) in list.iter_mut().enumerate() {
            p.priority = p.effective_priority();
            if p.name.trim().is_empty() {
                p.name = format!("Provider {}", i + 1);
            }
        }
        list.sort_by(|a, b| b.priority.cmp(&a.priority));
        list
    }

    pub fn has_model(&self) -> bool {
        if self.roles.any() {
            return true;
        }
        self.providers
            .iter()
            .any(|p| p.enabled && !p.base_url.trim().is_empty() && !p.model.trim().is_empty())
    }

    /// Provider used for model discovery and `/model` selection.
    pub fn active_provider(&self) -> ProviderConfig {
        if let Some(mut p) = self
            .providers
            .iter()
            .filter(|p| p.enabled && !p.base_url.trim().is_empty())
            .max_by_key(|p| p.effective_priority())
            .cloned()
        {
            p.priority = p.effective_priority();
            if p.name.trim().is_empty() {
                p.name = "Default".into();
            }
            return p;
        }
        ProviderConfig {
            name: "Default".into(),
            base_url: self.base_url.clone(),
            api_key: self.api_key.clone(),
            model: self.model.clone(),
            priority: 100,
            enabled: true,
        }
    }

    fn resolve_provider_named(&self, name: Option<&str>, _paths: &Paths) -> ProviderConfig {
        name.and_then(|n| {
            self.providers
                .iter()
                .find(|p| p.name == n && p.enabled && !p.base_url.trim().is_empty())
                .cloned()
        })
        .or_else(|| {
            self.providers
                .iter()
                .filter(|p| p.enabled && !p.base_url.trim().is_empty())
                .max_by_key(|p| p.effective_priority())
                .cloned()
        })
        .unwrap_or_else(|| ProviderConfig {
            name: "Default".into(),
            base_url: self.base_url.clone(),
            api_key: self.api_key.clone(),
            model: self.model.clone(),
            priority: 100,
            enabled: true,
        })
    }

    fn resolve_role_slot(&self, role: ModelRole, paths: &Paths) -> Option<ResolvedModel> {
        let rm = self.roles.get(role)?;
        if rm.model.trim().is_empty() {
            return None;
        }
        let provider = self.resolve_provider_named(rm.provider.as_deref(), paths);
        Some(ResolvedModel {
            provider,
            role: Some(role),
            model: rm.model.clone(),
            context_size: rm.context_size,
            features: rm.features.clone(),
        })
    }

    /// Resolve a role with graceful fallback to other configured roles, then
    /// to the provider's primary model.
    pub fn resolved_for_role(&self, role: ModelRole, paths: &Paths) -> Option<ResolvedModel> {
        let order = match role {
            ModelRole::Smart => [ModelRole::Smart, ModelRole::Balanced, ModelRole::Small],
            ModelRole::Balanced => [ModelRole::Balanced, ModelRole::Smart, ModelRole::Small],
            ModelRole::Small => [ModelRole::Small, ModelRole::Balanced, ModelRole::Smart],
        };
        for r in order {
            if let Some(m) = self.resolve_role_slot(r, paths) {
                return Some(m);
            }
        }
        let chain = self.provider_chain(paths);
        if let Some(p) = chain.into_iter().find(|p| !p.model.trim().is_empty()) {
            return Some(ResolvedModel {
                model: p.model.clone(),
                provider: p,
                role: None,
                context_size: None,
                features: Vec::new(),
            });
        }
        None
    }

    pub fn save(&self, paths: &Paths) -> std::io::Result<()> {
        fs::create_dir_all(&paths.root)?;
        let mut clean = self.clone();
        for (i, p) in clean.providers.iter_mut().enumerate() {
            p.priority = p.effective_priority();
            if p.name.trim().is_empty() {
                p.name = format!("Provider {}", i + 1);
            }
        }
        fs::write(paths.settings_file(), serde_json::to_string_pretty(&clean).unwrap())
    }

    /// Resolve API key from settings.
    pub fn resolve_api_key(&self, _paths: &Paths) -> Option<String> {
        self.api_key.as_ref().filter(|k| !k.is_empty()).cloned()
    }

    /// Base URL from provider settings.
    pub fn resolve_base_url(&self) -> String {
        self.base_url.clone()
    }
}

/// Trust decisions for project-local `.rambo/` resources.
#[derive(Clone, Debug, Default)]
pub struct TrustStore {
    pub map: std::collections::BTreeMap<String, bool>,
}

impl TrustStore {
    pub fn load(paths: &Paths) -> Self {
        let map = fs::read_to_string(paths.trust_file())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self { map }
    }
    pub fn save(&self, paths: &Paths) -> std::io::Result<()> {
        fs::create_dir_all(&paths.root)?;
        fs::write(paths.trust_file(), serde_json::to_string_pretty(&self.map).unwrap())
    }
    pub fn is_trusted(&self, project: &Path) -> bool {
        let key = fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
        self.map.get(&key.to_string_lossy().to_string()).copied().unwrap_or(false)
    }
    pub fn set(&mut self, project: &Path, trusted: bool, paths: &Paths) -> std::io::Result<()> {
        let key = fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
        self.map.insert(key.to_string_lossy().to_string(), trusted);
        self.save(paths)
    }
}

#[cfg(test)]
mod provider_tests {
    use super::*;

    fn p(name: &str, priority: u16, enabled: bool) -> ProviderConfig {
        ProviderConfig {
            name: name.into(),
            base_url: format!("http://{name}/v1"),
            api_key: None,
            model: format!("{name}-model"),
            priority,
            enabled,
        }
    }

    #[test]
    fn chain_sorts_by_priority_and_skips_disabled() {
        let mut s = Settings::default();
        s.providers = vec![p("low", 10, true), p("off", 100, false), p("high", 90, true), p("mid", 50, true)];
        let chain = s.provider_chain(&Paths::with_root("/tmp/rambo-test"));
        let names: Vec<_> = chain.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["high", "mid", "low"]);
    }

    #[test]
    fn priority_is_clamped_to_1_1000() {
        let s = Settings {
            providers: vec![p("zero", 0, true), p("over", 2000, true)],
            ..Settings::default()
        };
        let chain = s.provider_chain(&Paths::with_root("/tmp/rambo-test"));
        assert_eq!(chain[0].priority, 1000);
        assert_eq!(chain[1].priority, 1);
    }

    #[test]
    fn fresh_defaults_are_not_a_configured_provider() {
        let s = Settings::default();
        assert!(!s.has_provider());
        let mut configured = Settings::default();
        configured.providers = vec![p("p", 100, true)];
        assert!(configured.has_provider());
    }

    #[test]
    fn resolves_model_roles_with_fallbacks() {
        let paths = Paths::with_root("/tmp/rambo-test");
        let mut s = Settings::default();
        s.providers = vec![p("primary", 900, true)];
        s.roles.smart = Some(RoleModel {
            provider: Some("primary".into()),
            model: "big".into(),
            context_size: Some(200000),
            features: vec!["tools".into()],
        });
        let r = s.resolved_for_role(ModelRole::Smart, &paths).unwrap();
        assert_eq!(r.model, "big");
        assert_eq!(r.context_size, Some(200000));
        let fallback = s.resolved_for_role(ModelRole::Small, &paths).unwrap();
        assert_eq!(fallback.model, "big");
        assert_eq!(fallback.role, Some(ModelRole::Smart));
    }
}
