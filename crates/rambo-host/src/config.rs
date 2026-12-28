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
    #[serde(default = "default_project")]
    pub default_project: String,
    #[serde(default)]
    pub enable_bundled_path: bool,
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

/// Pre-rename default written into older settings.json files.
const LEGACY_DEFAULT_PROJECT: &str = "/tmp/besoeasy-rambo";

impl Default for Settings {
    fn default() -> Self {
        Self {
            model: default_model(),
            base_url: default_base_url(),
            api_key: None,
            max_tokens: None,
            permissions: Vec::new(),
            auto_approve: false,
            default_project: default_project(),
            enable_bundled_path: true,
        }
    }
}

impl Settings {
    pub fn load(paths: &Paths) -> Self {
        let file = paths.settings_file();
        let Ok(s) = fs::read_to_string(&file) else {
            return Self::default();
        };
        let mut settings: Self = serde_json::from_str(&s).unwrap_or_default();
        // Migrate the old default project; next save persists the new one.
        if settings.default_project == LEGACY_DEFAULT_PROJECT {
            settings.default_project = default_project();
        }
        settings
    }

    pub fn save(&self, paths: &Paths) -> std::io::Result<()> {
        fs::create_dir_all(&paths.root)?;
        fs::write(paths.settings_file(), serde_json::to_string_pretty(self).unwrap())
    }

    /// Resolve API key: settings -> auth.json -> env.
    pub fn resolve_api_key(&self, paths: &Paths) -> Option<String> {
        if let Some(k) = &self.api_key {
            if !k.is_empty() {
                return Some(k.clone());
            }
        }
        if let Ok(s) = fs::read_to_string(paths.auth_file()) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) {
                for key in ["api_key", "OPENAI_API_KEY"] {
                    if let Some(k) = v.get(key).and_then(|x| x.as_str()) {
                        if !k.is_empty() {
                            return Some(k.to_string());
                        }
                    }
                }
            }
        }
        std::env::var("RAMBO_API_KEY")
            .or_else(|_| std::env::var("OPENAI_API_KEY"))
            .ok()
            .filter(|k| !k.is_empty())
    }

    /// Resolve base URL: env overrides for local use, else settings.
    pub fn resolve_base_url(&self) -> String {
        std::env::var("RAMBO_BASE_URL")
            .or_else(|_| std::env::var("OPENAI_BASE_URL"))
            .unwrap_or_else(|_| self.base_url.clone())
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
