use crate::auth::compute_token;
use crate::network::detect_primary_lan_ip;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Config {
    #[serde(default = "default_media_path")]
    pub media_path: PathBuf,

    /// Additional media root directories (e.g. separate TV drive or external USB drive).
    #[serde(default)]
    pub extra_media_paths: Vec<PathBuf>,

    #[serde(default = "default_port")]
    pub port: u16,

    /// Base URL for video streaming (used in stream URLs returned to Stremio).
    /// Defaults to http://localhost:{port} if not set.
    #[serde(default)]
    pub base_url: Option<String>,

    /// Public URL for advertising the manifest install URL.
    /// If set, this is used in the home page and startup logs instead of base_url.
    /// Useful when the server is behind a reverse proxy or accessible publicly
    /// but streams video over a different (e.g. local) URL.
    #[serde(default)]
    pub public_url: Option<String>,

    #[serde(default)]
    pub tmdb_api_key: String,

    #[serde(default = "default_tmdb_base_url")]
    pub tmdb_base_url: String,

    #[serde(default = "default_tmdb_image_base_url")]
    pub tmdb_image_base_url: String,

    /// Optional password for protecting Stremio routes.
    /// When set, all Stremio routes are prefixed with a 128-character token derived from this password.
    #[serde(default)]
    pub password: Option<String>,

    /// Pre-computed auth token derived from PASSWORD. Not serialized — recomputed via with_computed_auth().
    #[serde(skip)]
    pub auth_token: Option<String>,

    /// Optional custom poster URL template. Supports `{imdb_id}` placeholder.
    /// Example: https://btttr.cc/poster/imdb/poster-default/{imdb_id}.jpg
    #[serde(default)]
    pub poster_url: Option<String>,

    /// Optional cron schedule for periodic media library scans.
    /// Supports standard 5-part ("0 3 * * *"), 6-part, or 7-part cron expressions.
    #[serde(default)]
    pub scan_cron: Option<String>,

    /// When enabled, video files that have no TMDB match are listed in a
    /// separate catalog so they can still be played in Stremio.
    #[serde(default)]
    pub unmatched_catalog: bool,
}

impl Default for Config {
    fn default() -> Self {
        let port = default_port();
        let base_url = detect_primary_lan_ip().map(|ip| format!("http://{}:{}", ip, port));
        Self {
            media_path: default_media_path(),
            extra_media_paths: Vec::new(),
            port,
            base_url,
            public_url: None,
            tmdb_api_key: String::new(),
            tmdb_base_url: default_tmdb_base_url(),
            tmdb_image_base_url: default_tmdb_image_base_url(),
            password: None,
            auth_token: None,
            poster_url: None,
            scan_cron: None,
            unmatched_catalog: false,
        }
    }
}

/// Where runtime configuration is persisted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigSource {
    /// Traditional `.env` file used in standalone CLI / Docker mode.
    EnvFile(PathBuf),
    /// Structured JSON configuration used by the Windows desktop app (`%APPDATA%\Lanio\config.json`).
    JsonFile(PathBuf),
}

impl ConfigSource {
    pub fn path(&self) -> &Path {
        match self {
            ConfigSource::EnvFile(p) | ConfigSource::JsonFile(p) => p,
        }
    }

    pub fn is_json(&self) -> bool {
        matches!(self, ConfigSource::JsonFile(_))
    }

    pub fn load(&self) -> anyhow::Result<Config> {
        match self {
            ConfigSource::EnvFile(_) => Config::from_env(),
            ConfigSource::JsonFile(p) => AppConfigStore::load_json(p),
        }
    }
}

/// Manages JSON config persistence in `%APPDATA%\Lanio\config.json` (and `.env` import)
/// for the Windows desktop host.
pub struct AppConfigStore;

impl AppConfigStore {
    pub fn default_config_dir() -> PathBuf {
        #[cfg(windows)]
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata).join("Lanio");
        }
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            return PathBuf::from(xdg).join("lanio");
        }
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            return PathBuf::from(home).join(".config").join("lanio");
        }
        PathBuf::from(".lanio")
    }

    pub fn default_config_path() -> PathBuf {
        Self::default_config_dir().join("config.json")
    }

    pub fn load_json(path: &Path) -> anyhow::Result<Config> {
        let raw = std::fs::read_to_string(path)
            .map_err(|e| anyhow::anyhow!("Failed to read config {:?}: {}", path, e))?;
        let cfg: Config = serde_json::from_str(&raw)
            .map_err(|e| anyhow::anyhow!("Failed to parse JSON config {:?}: {}", path, e))?;
        Ok(cfg.normalized())
    }

    pub fn save_json(path: &Path, config: &Config) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                anyhow::anyhow!("Failed to create config directory {:?}: {}", parent, e)
            })?;
        }
        let normalized = config.clone().normalized();
        let json = serde_json::to_string_pretty(&normalized)?;
        std::fs::write(path, format!("{}\n", json))
            .map_err(|e| anyhow::anyhow!("Failed to write config {:?}: {}", path, e))?;
        Ok(())
    }

    pub fn load_or_init_json(path: &Path) -> anyhow::Result<Config> {
        if path.exists() {
            Self::load_json(path)
        } else {
            let cfg = Config::default().normalized();
            Self::save_json(path, &cfg)?;
            Ok(cfg)
        }
    }

    /// Parses a `.env` file into a `Config` without mutating process environment variables.
    pub fn import_dotenv(dotenv_path: &Path) -> anyhow::Result<Config> {
        let content = std::fs::read_to_string(dotenv_path)
            .map_err(|e| anyhow::anyhow!("Failed to read .env {:?}: {}", dotenv_path, e))?;
        let mut map: HashMap<String, String> = HashMap::new();
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once('=') {
                let val = v
                    .trim()
                    .trim_matches('"')
                    .trim_matches('\'')
                    .to_string();
                map.insert(k.trim().to_ascii_uppercase(), val);
            }
        }

        let mut cfg = Config::default();
        if let Some(v) = map.get("MEDIA_PATH").filter(|s| !s.is_empty()) {
            cfg.media_path = PathBuf::from(v);
        }
        if let Some(v) = map.get("EXTRA_MEDIA_PATHS").filter(|s| !s.is_empty()) {
            cfg.extra_media_paths = v
                .split([';', ','])
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .collect();
        }
        if let Some(v) = map.get("PORT").and_then(|s| s.parse::<u16>().ok()) {
            if v > 0 {
                cfg.port = v;
            }
        }
        if let Some(v) = map.get("BASE_URL") {
            cfg.base_url = if v.is_empty() { None } else { Some(v.clone()) };
        }
        if let Some(v) = map.get("PUBLIC_URL") {
            cfg.public_url = if v.is_empty() { None } else { Some(v.clone()) };
        }
        if let Some(v) = map.get("TMDB_API_KEY") {
            cfg.tmdb_api_key = v.clone();
        }
        if let Some(v) = map.get("TMDB_BASE_URL").filter(|s| !s.is_empty()) {
            cfg.tmdb_base_url = v.clone();
        }
        if let Some(v) = map.get("TMDB_IMAGE_BASE_URL").filter(|s| !s.is_empty()) {
            cfg.tmdb_image_base_url = v.clone();
        }
        if let Some(v) = map.get("PASSWORD") {
            cfg.password = if v.is_empty() { None } else { Some(v.clone()) };
        }
        if let Some(v) = map.get("POSTER_URL") {
            cfg.poster_url = if v.is_empty() { None } else { Some(v.clone()) };
        }
        if let Some(v) = map.get("SCAN_CRON") {
            cfg.scan_cron = if v.is_empty() { None } else { Some(v.clone()) };
        }
        if let Some(v) = map.get("UNMATCHED_CATALOG") {
            cfg.unmatched_catalog = matches!(v.to_ascii_lowercase().as_str(), "true" | "1" | "yes");
        }
        Ok(cfg.normalized())
    }
}

fn default_media_path() -> PathBuf {
    #[cfg(windows)]
    if let Some(home) = std::env::var_os("USERPROFILE") {
        return PathBuf::from(home).join("Videos");
    }
    PathBuf::from("/media")
}

fn default_port() -> u16 {
    8078
}

fn default_tmdb_base_url() -> String {
    "https://api.themoviedb.org/3".to_string()
}

fn default_tmdb_image_base_url() -> String {
    "https://image.tmdb.org/t/p/w500".to_string()
}

fn non_empty_opt(opt: Option<String>) -> Option<String> {
    opt.and_then(|s| {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

impl Config {
    /// Returns all configured media root folders (primary `media_path` first,
    /// followed by deduplicated `extra_media_paths`).
    pub fn all_media_paths(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut push_unique = |p: &Path| {
            let s = p.to_string_lossy().trim().to_string();
            if s.is_empty() {
                return;
            }
            let cand = PathBuf::from(s);
            if !out.iter().any(|existing: &PathBuf| existing == &cand) {
                out.push(cand);
            }
        };
        push_unique(&self.media_path);
        for extra in &self.extra_media_paths {
            push_unique(extra);
        }
        out
    }

    pub fn normalized(mut self) -> Self {
        self.base_url = non_empty_opt(self.base_url);
        self.public_url = non_empty_opt(self.public_url);
        self.poster_url = non_empty_opt(self.poster_url);
        self.scan_cron = non_empty_opt(self.scan_cron);
        self.password = non_empty_opt(self.password);
        self.auth_token = self.password.as_ref().map(|p| compute_token(p));
        let primary = self.media_path.clone();
        let mut seen = Vec::new();
        seen.push(primary);
        self.extra_media_paths.retain(|p| {
            let trimmed = p.to_string_lossy().trim().to_string();
            if trimmed.is_empty() {
                return false;
            }
            let pb = PathBuf::from(trimmed);
            if seen.contains(&pb) {
                false
            } else {
                seen.push(pb);
                true
            }
        });
        self
    }

    pub fn from_env() -> anyhow::Result<Self> {
        let config: Config = envy::from_env()
            .map_err(|e| anyhow::anyhow!("Failed to load config from environment: {}", e))?;
        Ok(config.normalized())
    }

    /// Returns true if the given token matches the configured auth token,
    /// or if no password is configured.
    pub fn is_valid_token(&self, token: &str) -> bool {
        match &self.auth_token {
            Some(expected) => token == expected.as_str(),
            None => true,
        }
    }

    /// Returns a poster URL for the given IMDb ID if `poster_url` is configured.
    /// Replaces `{imdb_id}`, `{imdbId}`, or `{id}` placeholders with the provided IMDb ID.
    pub fn poster_url_for(&self, imdb_id: &str) -> Option<String> {
        self.poster_url.as_ref().and_then(|template| {
            let trimmed = template.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(
                    trimmed
                        .replace("{imdb_id}", imdb_id)
                        .replace("{imdbId}", imdb_id)
                        .replace("{id}", imdb_id),
                )
            }
        })
    }

    /// Returns the parsed cron schedule if `scan_cron` is configured and valid.
    pub fn parsed_scan_cron(&self) -> anyhow::Result<Option<cron::Schedule>> {
        use std::str::FromStr;

        self.scan_cron
            .as_deref()
            .map(|expr| {
                // If 5 fields (standard Unix cron without seconds), prepend "0 " for seconds
                let s = if expr.split_whitespace().count() == 5 {
                    format!("0 {expr}")
                } else {
                    expr.to_string()
                };
                cron::Schedule::from_str(&s)
                    .map_err(|e| anyhow::anyhow!("Failed to parse SCAN_CRON '{}': {}", expr, e))
            })
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_with_password(password: &str) -> Config {
        Config {
            media_path: default_media_path(),
            extra_media_paths: Vec::new(),
            port: default_port(),
            base_url: None,
            public_url: None,
            tmdb_api_key: String::new(),
            tmdb_base_url: default_tmdb_base_url(),
            tmdb_image_base_url: default_tmdb_image_base_url(),
            password: Some(password.to_string()),
            auth_token: Some(compute_token(password)),
            poster_url: None,
            scan_cron: None,
            unmatched_catalog: false,
        }
    }

    fn config_no_auth() -> Config {
        Config {
            media_path: default_media_path(),
            extra_media_paths: Vec::new(),
            port: default_port(),
            base_url: None,
            public_url: None,
            tmdb_api_key: String::new(),
            tmdb_base_url: default_tmdb_base_url(),
            tmdb_image_base_url: default_tmdb_image_base_url(),
            password: None,
            auth_token: None,
            poster_url: None,
            scan_cron: None,
            unmatched_catalog: false,
        }
    }

    #[test]
    fn valid_token_accepted() {
        let config = config_with_password("secret");
        let token = compute_token("secret");
        assert!(config.is_valid_token(&token));
    }

    #[test]
    fn wrong_token_rejected() {
        let config = config_with_password("secret");
        let wrong = compute_token("wrong_password");
        assert!(!config.is_valid_token(&wrong));
    }

    #[test]
    fn no_auth_accepts_any_token() {
        let config = config_no_auth();
        assert!(config.is_valid_token("anything"));
        assert!(config.is_valid_token(""));
    }

    #[test]
    fn empty_string_token_rejected_when_auth_set() {
        let config = config_with_password("secret");
        assert!(!config.is_valid_token(""));
    }

    #[test]
    fn auth_token_derived_from_password() {
        let config = config_with_password("mypass");
        assert_eq!(
            config.auth_token.as_deref(),
            Some(compute_token("mypass").as_str())
        );
    }

    #[test]
    fn poster_url_for_none_when_unconfigured() {
        let config = config_no_auth();
        assert_eq!(config.poster_url_for("tt1234567"), None);
    }

    #[test]
    fn poster_url_for_none_when_empty_or_whitespace() {
        let mut config = config_no_auth();
        config.poster_url = Some("".to_string());
        assert_eq!(config.poster_url_for("tt1234567"), None);

        config.poster_url = Some("   ".to_string());
        assert_eq!(config.poster_url_for("tt1234567"), None);
    }

    #[test]
    fn poster_url_for_replaces_imdb_id_placeholder() {
        let mut config = config_no_auth();
        config.poster_url =
            Some("https://btttr.cc/poster/imdb/poster-default/{imdb_id}.jpg".to_string());
        assert_eq!(
            config.poster_url_for("tt1234567"),
            Some("https://btttr.cc/poster/imdb/poster-default/tt1234567.jpg".to_string())
        );
    }

    #[test]
    fn poster_url_for_supports_alternative_placeholders() {
        let mut config = config_no_auth();
        config.poster_url = Some("https://example.com/posters/{imdbId}.png".to_string());
        assert_eq!(
            config.poster_url_for("tt1234567"),
            Some("https://example.com/posters/tt1234567.png".to_string())
        );

        config.poster_url = Some("https://example.com/posters/{id}.png".to_string());
        assert_eq!(
            config.poster_url_for("tt1234567"),
            Some("https://example.com/posters/tt1234567.png".to_string())
        );
    }

    #[test]
    fn config_from_env_parses_poster_url() {
        std::env::set_var("TMDB_API_KEY", "test_key");
        std::env::set_var(
            "POSTER_URL",
            "https://btttr.cc/poster/imdb/poster-default/{imdb_id}.jpg",
        );
        let config = Config::from_env().unwrap();
        assert_eq!(
            config.poster_url.as_deref(),
            Some("https://btttr.cc/poster/imdb/poster-default/{imdb_id}.jpg")
        );
        std::env::remove_var("POSTER_URL");
    }

    #[test]
    fn parsed_scan_cron_supports_5_and_6_fields() {
        let mut config = config_no_auth();
        config.scan_cron = Some("0 3 * * *".to_string());
        assert!(config.parsed_scan_cron().unwrap().is_some());

        config.scan_cron = Some("0 0 3 * * *".to_string());
        assert!(config.parsed_scan_cron().unwrap().is_some());
    }

    #[test]
    fn parsed_scan_cron_rejects_invalid_expressions() {
        let mut config = config_no_auth();
        config.scan_cron = Some("invalid cron".to_string());
        assert!(config.parsed_scan_cron().is_err());
    }

    #[test]
    fn config_from_env_parses_scan_cron() {
        std::env::set_var("TMDB_API_KEY", "test_key");

        std::env::set_var("SCAN_CRON", "0 3 * * *");
        let config = Config::from_env().unwrap();
        assert_eq!(config.scan_cron.as_deref(), Some("0 3 * * *"));
        assert!(config.parsed_scan_cron().unwrap().is_some());

        std::env::set_var("SCAN_CRON", "   ");
        let config_empty = Config::from_env().unwrap();
        assert_eq!(config_empty.scan_cron, None);
        assert!(config_empty.parsed_scan_cron().unwrap().is_none());

        std::env::remove_var("SCAN_CRON");
    }

    #[test]
    fn unmatched_catalog_defaults_to_disabled() {
        let config = config_no_auth();
        assert!(!config.unmatched_catalog);
    }

    #[test]
    fn config_from_env_parses_unmatched_catalog() {
        std::env::set_var("TMDB_API_KEY", "test_key");

        std::env::set_var("UNMATCHED_CATALOG", "true");
        let config = Config::from_env().unwrap();
        assert!(config.unmatched_catalog);

        std::env::set_var("UNMATCHED_CATALOG", "false");
        let config = Config::from_env().unwrap();
        assert!(!config.unmatched_catalog);

        std::env::remove_var("UNMATCHED_CATALOG");
    }

    #[test]
    fn json_config_roundtrip_computes_auth_token() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("config.json");

        let cfg = Config {
            media_path: dir.path().to_path_buf(),
            extra_media_paths: Vec::new(),
            port: 9090,
            base_url: Some("http://192.168.1.50:9090".to_string()),
            public_url: None,
            tmdb_api_key: "tmdb_123".to_string(),
            tmdb_base_url: default_tmdb_base_url(),
            tmdb_image_base_url: default_tmdb_image_base_url(),
            password: Some("hunter2".to_string()),
            auth_token: None,
            poster_url: None,
            scan_cron: Some("0 3 * * *".to_string()),
            unmatched_catalog: true,
        };

        AppConfigStore::save_json(&cfg_path, &cfg).unwrap();
        let loaded = AppConfigStore::load_json(&cfg_path).unwrap();
        assert_eq!(loaded.port, 9090);
        assert_eq!(loaded.tmdb_api_key, "tmdb_123");
        assert!(loaded.unmatched_catalog);
        assert_eq!(
            loaded.auth_token.as_deref(),
            Some(compute_token("hunter2").as_str())
        );
    }

    #[test]
    fn import_dotenv_parses_values_without_mutating_env() {
        let dir = tempfile::tempdir().unwrap();
        let env_path = dir.path().join(".env");
        std::fs::write(
            &env_path,
            "MEDIA_PATH=D:\\Movies\nPORT=8123\nTMDB_API_KEY=abc\nUNMATCHED_CATALOG=true\nPASSWORD=secret\n",
        )
        .unwrap();

        let cfg = AppConfigStore::import_dotenv(&env_path).unwrap();
        assert_eq!(cfg.media_path, PathBuf::from("D:\\Movies"));
        assert_eq!(cfg.port, 8123);
        assert_eq!(cfg.tmdb_api_key, "abc");
        assert!(cfg.unmatched_catalog);
        assert_eq!(
            cfg.auth_token.as_deref(),
            Some(compute_token("secret").as_str())
        );
    }
}
