//! Server settings (kept in the SQLite database; `sieve.toml` is only an import format) + secrets from the environment.
//!
//! Secrets are never stored: the ones sieve checks (passwords, session and forwarder tokens) are stored as hashes,
//! and the ones sieve must present to others (API keys, shared secrets) come from the environment only.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_listen")]
    pub listen: String,
    #[serde(default = "default_retention")]
    pub hidden_retention_days: u32,
    /// Directory with the Flutter web build; when set, the app is served at `/`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_root: Option<String>,
    /// Address people use to reach this server, e.g. `https://sieve.example.com` (needed for Google sign-in).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_url: Option<String>,
    /// Address of the web app when another host serves it, e.g. `https://app.example.com`: that page may call
    /// this API from the browser (CORS), and Google sign-in sends web users back there. Default: `public_url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_url: Option<String>,
    #[serde(default)]
    pub auth: AuthToml,
    #[serde(default)]
    pub ai: AiConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matrix: Option<MatrixToml>,
    #[serde(default)]
    pub bridges: Vec<BridgeToml>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AuthToml {
    /// Whether new people may create accounts (with a password or Google).
    #[serde(default = "yes")]
    pub registration: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub google: Option<GoogleToml>,
}

impl Default for AuthToml {
    fn default() -> Self {
        Self { registration: true, google: None }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GoogleToml {
    pub client_id: String,
    #[serde(default = "default_google_auth_url")]
    pub auth_url: String,
    #[serde(default = "default_google_token_url")]
    pub token_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AiConfig {
    /// `auto` (default): Claude if ANTHROPIC_API_KEY is set, else OpenRouter if OPENROUTER_API_KEY is set.
    #[serde(default)]
    pub provider: AiProvider,
    /// Claude model.
    #[serde(default = "default_model")]
    pub model: String,
    /// Claude API.
    #[serde(default = "default_base_url")]
    pub base_url: String,
    /// OpenRouter model; the default, `openrouter/free`, routes to whichever models are free.
    #[serde(default = "default_openrouter_model")]
    pub openrouter_model: String,
    #[serde(default = "default_openrouter_base_url")]
    pub openrouter_base_url: String,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AiProvider {
    #[default]
    Auto,
    Anthropic,
    OpenRouter,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            provider: AiProvider::Auto,
            model: default_model(),
            base_url: default_base_url(),
            openrouter_model: default_openrouter_model(),
            openrouter_base_url: default_openrouter_base_url(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MatrixToml {
    pub homeserver: String,
    #[serde(default)]
    pub prefixes: HashMap<String, String>,
}

/// A mautrix (bridgev2) bridge whose provisioning API sieve drives for logins.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BridgeToml {
    /// Network id used in messages and rules, e.g. "whatsapp".
    pub network: String,
    /// Shown in the app, e.g. "WhatsApp".
    pub name: String,
    /// The bridge's appservice listener, e.g. `http://mautrix-whatsapp:29318`.
    pub url: String,
}

fn yes() -> bool {
    true
}
fn default_listen() -> String {
    "127.0.0.1:8787".into()
}
fn default_retention() -> u32 {
    14
}
fn default_model() -> String {
    crate::classifier::claude::DEFAULT_MODEL.into()
}
fn default_base_url() -> String {
    "https://api.anthropic.com".into()
}
fn default_openrouter_model() -> String {
    crate::classifier::openrouter::DEFAULT_MODEL.into()
}
fn default_openrouter_base_url() -> String {
    crate::classifier::openrouter::DEFAULT_BASE_URL.into()
}
fn default_google_auth_url() -> String {
    "https://accounts.google.com/o/oauth2/v2/auth".into()
}
fn default_google_token_url() -> String {
    "https://oauth2.googleapis.com/token".into()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Secrets {
    pub anthropic_api_key: Option<String>,
    pub openrouter_api_key: Option<String>,
    pub google_client_secret: Option<String>,
    pub matrix_registration_token: Option<String>,
    pub bridge_secret: Option<String>,
    /// Derives each account's Matrix password (so no password or token is stored).
    pub secret_key: Option<String>,
}

/// Where the server settings live in the database.
const SETTINGS_KEY: &str = "settings";

impl Config {
    pub fn load(path: impl AsRef<Path>) -> anyhow::Result<Config> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;
        Self::parse(&text).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))
    }

    pub fn parse(toml_text: &str) -> anyhow::Result<Config> {
        if toml_text.parse::<toml::Table>().is_ok_and(|t| t.contains_key("db_path")) {
            anyhow::bail!("db_path is no longer a setting: set the SIEVE_DB environment variable (settings live in that database)");
        }
        let c: Config = toml::from_str(toml_text)?;
        c.validate()?;
        Ok(c)
    }

    fn validate(&self) -> anyhow::Result<()> {
        let c = self;
        let http_url = |name: &str, v: &str| -> anyhow::Result<()> {
            match reqwest::Url::parse(v) {
                Ok(u) if matches!(u.scheme(), "http" | "https") && u.host_str().is_some() => Ok(()),
                _ => anyhow::bail!("{name} must be a full http(s) URL such as https://example.com, not {v:?}"),
            }
        };
        if c.listen.parse::<std::net::SocketAddr>().is_err() {
            anyhow::bail!("listen must be an address and port such as 0.0.0.0:8787, not {:?}", c.listen);
        }
        if let Some(u) = &c.public_url {
            http_url("public_url", u)?;
        }
        if let Some(u) = &c.web_url {
            http_url("web_url", u)?;
        }
        http_url("ai.base_url", &c.ai.base_url)?;
        http_url("ai.openrouter_base_url", &c.ai.openrouter_base_url)?;
        if let Some(g) = &c.auth.google {
            http_url("auth.google.auth_url", &g.auth_url)?;
            http_url("auth.google.token_url", &g.token_url)?;
        }
        if let Some(m) = &c.matrix {
            http_url("matrix.homeserver", &m.homeserver)?;
        }
        let mut seen = std::collections::HashSet::new();
        for b in &c.bridges {
            http_url(&format!("bridges[{}].url", b.network), &b.url)?;
            if !seen.insert(b.network.as_str()) {
                anyhow::bail!("bridges: network {:?} is listed twice", b.network);
            }
        }
        if c.auth.google.is_some() && c.public_url.is_none() {
            anyhow::bail!("[auth.google] needs public_url (Google redirects back to {{public_url}}/v1/auth/google/callback)");
        }
        if !c.bridges.is_empty() && c.matrix.is_none() {
            anyhow::bail!("[[bridges]] need [matrix]: bridged chats reach sieve through the Matrix homeserver");
        }
        Ok(())
    }

    /// The settings as TOML (what `sieve config show` prints; `sieve config import` reads it back).
    pub fn to_toml(&self) -> anyhow::Result<String> {
        Ok(toml::to_string(self)?)
    }

    fn from_value(v: Value) -> anyhow::Result<Config> {
        let c: Config = serde_json::from_value(v)?;
        c.validate()?;
        Ok(c)
    }

    /// The server settings stored in the database, or None if none were saved yet.
    pub fn load_from(db: &crate::store::Db) -> anyhow::Result<Option<Config>> {
        match db.server_value(SETTINGS_KEY)? {
            Some(json) => Ok(Some(
                Self::from_value(serde_json::from_str(&json)?).map_err(|e| anyhow::anyhow!("settings in the database: {e}"))?,
            )),
            None => Ok(None),
        }
    }

    pub fn save_to(&self, db: &crate::store::Db) -> anyhow::Result<()> {
        db.set_server_value(SETTINGS_KEY, &serde_json::to_string(self)?)
    }

    /// A copy with one setting changed: `key` is a dotted path (`ai.model`, `auth.registration`), `raw` is JSON
    /// (`false`, `30`, `{"homeserver":"…"}`) or else plain text. Unknown keys and wrong types are refused.
    pub fn with_setting(&self, key: &str, raw: &str) -> anyhow::Result<Config> {
        let value = serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.to_owned()));
        let mut root = serde_json::to_value(self)?;
        let (parents, last) = split_key(key)?;
        let mut node = &mut root;
        for part in parents {
            let obj = node.as_object_mut().ok_or_else(|| anyhow::anyhow!("{key}: {part} is not a section"))?;
            node = obj.entry(part.to_owned()).or_insert_with(|| Value::Object(Default::default()));
        }
        node.as_object_mut().ok_or_else(|| anyhow::anyhow!("{key}: not inside a section"))?.insert(last.to_owned(), value);
        Self::from_value(root).map_err(|e| anyhow::anyhow!("{key}: {e}"))
    }

    /// A copy with one setting back at its default (removing a whole section, e.g. `matrix`, turns it off).
    pub fn without_setting(&self, key: &str) -> anyhow::Result<Config> {
        let mut root = serde_json::to_value(self)?;
        let (parents, last) = split_key(key)?;
        let mut node = Some(&mut root);
        for part in parents {
            node = node.and_then(|n| n.get_mut(part));
        }
        if let Some(obj) = node.and_then(Value::as_object_mut) {
            obj.remove(last);
        }
        Self::from_value(root).map_err(|e| anyhow::anyhow!("{key}: {e}"))
    }

    /// `env` is injected for testability; production passes `|k| std::env::var(k).ok()`.
    pub fn secrets(&self, env: impl Fn(&str) -> Option<String>) -> anyhow::Result<Secrets> {
        let get = |k: &str| env(k).map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
        let require = |k: &str, why: &str| get(k).ok_or_else(|| anyhow::anyhow!("environment variable {k} must be set ({why})"));
        let google_client_secret = match self.auth.google {
            Some(_) => Some(require("SIEVE_GOOGLE_CLIENT_SECRET", "[auth.google] is configured")?),
            None => None,
        };
        let matrix_registration_token = match self.matrix {
            Some(_) => Some(require("SIEVE_MATRIX_REGISTRATION_TOKEN", "[matrix] is configured")?),
            None => None,
        };
        let bridge_secret = match self.bridges.is_empty() {
            false => {
                let s = require("SIEVE_BRIDGE_SECRET", "[[bridges]] are configured")?;
                if s.len() < 16 {
                    anyhow::bail!("SIEVE_BRIDGE_SECRET must be at least 16 characters (bridges disable provisioning otherwise)");
                }
                Some(s)
            }
            true => None,
        };
        let secret_key = match self.matrix {
            Some(_) => {
                let k = require("SIEVE_SECRET_KEY", "[matrix] is configured; Matrix passwords are derived from it")?;
                if k.len() < 32 {
                    anyhow::bail!("SIEVE_SECRET_KEY must be at least 32 characters");
                }
                Some(k)
            }
            None => None,
        };
        Ok(Secrets {
            anthropic_api_key: get("ANTHROPIC_API_KEY"),
            openrouter_api_key: get("OPENROUTER_API_KEY"),
            google_client_secret, matrix_registration_token, bridge_secret, secret_key })
    }

    /// Ghost-user prefixes → network: defaults merged with `[matrix.prefixes]`, longest prefix first.
    pub fn matrix_prefixes(&self) -> Vec<(String, String)> {
        let mut prefixes = crate::connectors::matrix::default_prefixes();
        for (prefix, network) in self.matrix.iter().flat_map(|m| &m.prefixes) {
            match prefixes.iter_mut().find(|(p, _)| p == prefix) {
                Some(entry) => entry.1 = network.clone(),
                None => prefixes.push((prefix.clone(), network.clone())),
            }
        }
        // Longest prefix first so specific overrides beat general ones.
        prefixes.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        prefixes
    }
}

fn split_key(key: &str) -> anyhow::Result<(Vec<&str>, &str)> {
    let mut parts: Vec<&str> = key.split('.').collect();
    if parts.iter().any(|p| p.is_empty()) {
        anyhow::bail!("not a setting name: {key:?}");
    }
    let last = parts.pop().expect("split yields at least one part");
    Ok((parts, last))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| pairs.iter().find(|(a, _)| *a == k).map(|(_, v)| v.to_string())
    }

    #[test]
    fn config_parses_example() {
        let c = Config::load(concat!(env!("CARGO_MANIFEST_DIR"), "/sieve.example.toml")).unwrap();
        assert_eq!(c.listen, "127.0.0.1:8787");
        assert_eq!(c.hidden_retention_days, 14);
        assert_eq!(c.ai.model, "claude-opus-5-5");
        assert_eq!(c.matrix.as_ref().unwrap().homeserver, "http://tuwunel:8008");
        assert_eq!(c.bridges.iter().map(|b| b.network.as_str()).collect::<Vec<_>>(), ["whatsapp", "telegram"]);
        assert!(c.auth.registration);
    }

    #[test]
    fn empty_config_uses_defaults() {
        let c = Config::parse("").unwrap();
        assert_eq!((c.listen.as_str(), c.hidden_retention_days), ("127.0.0.1:8787", 14));
        assert_eq!(c.ai, AiConfig::default());
        assert!(c.matrix.is_none() && c.bridges.is_empty() && c.auth.google.is_none());
        assert!(c.auth.registration, "sign-up is open by default");
        assert_eq!(c.web_root, None, "web app is off unless configured");
        let s = c.secrets(env(&[])).unwrap();
        assert_eq!(s, Secrets { anthropic_api_key: None, openrouter_api_key: None, google_client_secret: None, matrix_registration_token: None, bridge_secret: None, secret_key: None });
    }

    #[test]
    fn web_root_is_configurable() {
        let c = Config::parse("web_root = \"/srv/web\"").unwrap();
        assert_eq!(c.web_root.as_deref(), Some("/srv/web"));
    }

    #[test]
    fn typo_in_config_is_an_error() {
        assert!(Config::parse("listne = \"0.0.0.0:1\"").is_err());
        assert!(Config::parse("[auth]\nregistraton = false").is_err());
    }

    #[test]
    fn google_needs_public_url_and_secret() {
        assert!(Config::parse("[auth.google]\nclient_id = \"cid\"").is_err(), "public_url required");
        let c = Config::parse("public_url = \"https://s.example\"\n[auth.google]\nclient_id = \"cid\"").unwrap();
        let g = c.auth.google.as_ref().unwrap();
        assert_eq!(g.token_url, "https://oauth2.googleapis.com/token");
        assert!(c.secrets(env(&[])).is_err());
        let s = c.secrets(env(&[("SIEVE_GOOGLE_CLIENT_SECRET", "gs")])).unwrap();
        assert_eq!(s.google_client_secret.as_deref(), Some("gs"));
    }

    #[test]
    fn matrix_and_bridges_need_their_secrets() {
        let base = "[matrix]\nhomeserver = \"http://h\"\n";
        let c = Config::parse(base).unwrap();
        assert!(c.secrets(env(&[("SIEVE_SECRET_KEY", KEY)])).is_err(), "registration token required");
        assert!(c.secrets(env(&[("SIEVE_MATRIX_REGISTRATION_TOKEN", "r")])).is_err(), "secret key required");
        assert!(c.secrets(env(&[("SIEVE_MATRIX_REGISTRATION_TOKEN", "r"), ("SIEVE_SECRET_KEY", "too-short")])).is_err());
        let s = c.secrets(env(&[("SIEVE_MATRIX_REGISTRATION_TOKEN", "r"), ("SIEVE_SECRET_KEY", KEY)])).unwrap();
        assert_eq!((s.matrix_registration_token.as_deref(), s.secret_key.as_deref()), (Some("r"), Some(KEY)));

        let with_bridge = format!("{base}[[bridges]]\nnetwork = \"whatsapp\"\nname = \"WhatsApp\"\nurl = \"http://wa:29318\"\n");
        let c = Config::parse(&with_bridge).unwrap();
        assert!(c.secrets(env(&[("SIEVE_MATRIX_REGISTRATION_TOKEN", "r"), ("SIEVE_SECRET_KEY", KEY)])).is_err(), "bridge secret required");
        assert!(c.secrets(env(&[("SIEVE_MATRIX_REGISTRATION_TOKEN", "r"), ("SIEVE_SECRET_KEY", KEY), ("SIEVE_BRIDGE_SECRET", "short")])).is_err());
        let s = c
            .secrets(env(&[("SIEVE_MATRIX_REGISTRATION_TOKEN", "r"), ("SIEVE_SECRET_KEY", KEY), ("SIEVE_BRIDGE_SECRET", "0123456789abcdef")]))
            .unwrap();
        assert_eq!(s.bridge_secret.as_deref(), Some("0123456789abcdef"));
        assert!(Config::parse("[[bridges]]\nnetwork = \"w\"\nname = \"W\"\nurl = \"http://w\"").is_err(), "bridges without matrix");
    }

    const KEY: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn db_path_comes_from_the_environment_now() {
        let err = Config::parse("db_path = \"x.db\"").unwrap_err().to_string();
        assert!(err.contains("SIEVE_DB"), "{err}");
    }

    #[test]
    fn settings_are_kept_in_the_database() {
        let db = crate::store::Db::open_memory().unwrap();
        assert_eq!(Config::load_from(&db).unwrap(), None, "a new database has no settings");
        let c = Config::parse(include_str!("../sieve.example.toml")).unwrap();
        c.save_to(&db).unwrap();
        assert_eq!(Config::load_from(&db).unwrap(), Some(c));
    }

    #[test]
    fn shown_settings_import_back_unchanged() {
        let c = Config::parse(include_str!("../sieve.example.toml")).unwrap();
        assert_eq!(Config::parse(&c.to_toml().unwrap()).unwrap(), c);
    }

    #[test]
    fn set_changes_one_setting_and_validates() {
        let c = Config::parse("").unwrap();
        assert_eq!(c.with_setting("ai.model", "claude-haiku-5-5").unwrap().ai.model, "claude-haiku-5-5");
        assert_eq!(c.with_setting("hidden_retention_days", "30").unwrap().hidden_retention_days, 30);
        assert!(!c.with_setting("auth.registration", "false").unwrap().auth.registration);
        assert_eq!(c.with_setting("public_url", "https://s.example").unwrap().public_url.as_deref(), Some("https://s.example"));
        assert_eq!(c.with_setting("web_url", "https://app.example").unwrap().web_url.as_deref(), Some("https://app.example"));
        let err = c.with_setting("ai.modle", "x").unwrap_err().to_string();
        assert!(err.contains("modle"), "typos are refused: {err}");
        assert!(c.with_setting("hidden_retention_days", "lots").is_err(), "wrong type");
        assert!(c.with_setting("auth.google", r#"{"client_id":"cid"}"#).is_err(), "Google still needs public_url");
        let b = c
            .with_setting("matrix", r#"{"homeserver":"http://h"}"#)
            .unwrap()
            .with_setting("bridges", r#"[{"network":"whatsapp","name":"WhatsApp","url":"http://wa"}]"#)
            .unwrap();
        assert_eq!((b.bridges.len(), b.matrix.unwrap().homeserver.as_str()), (1, "http://h"));
        let back = c.with_setting("listen", "0.0.0.0:1").unwrap().without_setting("listen").unwrap();
        assert_eq!(back.listen, "127.0.0.1:8787", "unset returns to the default");
        assert!(c.without_setting("matrix.homeserver").is_ok(), "unsetting something that isn't set is fine");
    }

    /// Values that would make sieve panic or misbehave later are refused when set.
    #[test]
    fn addresses_are_checked_when_set() {
        let c = Config::parse("").unwrap();
        for (key, bad) in [
            ("public_url", "sieve.example.com"),
            ("public_url", "ftp://sieve.example.com"),
            ("web_url", "app.example.com"),
            ("listen", "localhost"),
            ("matrix", r#"{"homeserver":"tuwunel:8008"}"#),
            ("ai.base_url", "api.anthropic.com"),
        ] {
            assert!(c.with_setting(key, bad).is_err(), "{key} = {bad} must be refused");
        }
        let g = c.with_setting("public_url", "https://s.example").unwrap();
        assert!(g.with_setting("auth.google", r#"{"client_id":"c","token_url":"oauth2.googleapis.com/token"}"#).is_err());
        let m = c.with_setting("matrix", r#"{"homeserver":"http://tuwunel:8008"}"#).unwrap();
        assert!(m.with_setting("bridges", r#"[{"network":"whatsapp","name":"WhatsApp","url":"mautrix-whatsapp:29318"}]"#).is_err());
        let twice = r#"[{"network":"whatsapp","name":"A","url":"http://a"},{"network":"whatsapp","name":"B","url":"http://b"}]"#;
        let err = m.with_setting("bridges", twice).unwrap_err().to_string();
        assert!(err.contains("whatsapp"), "duplicate networks: {err}");
        assert!(c.with_setting("listen", "0.0.0.0:8787").is_ok() && c.with_setting("listen", "[::]:8787").is_ok());
    }

    #[test]
    fn prefix_overrides_merge_with_defaults() {
        let c = Config::parse("[matrix]\nhomeserver = \"http://h\"\n[matrix.prefixes]\n\"wa_\" = \"whatsapp\"\n\"telegram_\" = \"tg\"").unwrap();
        let p = c.matrix_prefixes();
        let get = |x: &str| p.iter().find(|(a, _)| a == x).map(|(_, n)| n.as_str());
        assert_eq!(get("wa_"), Some("whatsapp"));
        assert_eq!(get("telegram_"), Some("tg"), "override wins");
        assert_eq!(get("signal_"), Some("signal"), "defaults kept");
    }
}
