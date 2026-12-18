//! `sieve.toml` + secrets from the environment.

use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_listen")]
    pub listen: String,
    #[serde(default = "default_db")]
    pub db_path: String,
    #[serde(default = "default_retention")]
    pub hidden_retention_days: u32,
    /// Directory with the Flutter web build; when set, the app is served at `/`.
    #[serde(default)]
    pub web_root: Option<String>,
    /// Address people use to reach this server, e.g. `https://sieve.example.com` (needed for Google sign-in).
    #[serde(default)]
    pub public_url: Option<String>,
    #[serde(default)]
    pub auth: AuthToml,
    #[serde(default)]
    pub ai: AiConfig,
    pub matrix: Option<MatrixToml>,
    #[serde(default)]
    pub bridges: Vec<BridgeToml>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AuthToml {
    /// Whether new people may create accounts (with a password or Google).
    #[serde(default = "yes")]
    pub registration: bool,
    pub google: Option<GoogleToml>,
}

impl Default for AuthToml {
    fn default() -> Self {
        Self { registration: true, google: None }
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GoogleToml {
    pub client_id: String,
    #[serde(default = "default_google_auth_url")]
    pub auth_url: String,
    #[serde(default = "default_google_token_url")]
    pub token_url: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AiConfig {
    #[serde(default = "default_model")]
    pub model: String,
    #[serde(default = "default_base_url")]
    pub base_url: String,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self { model: default_model(), base_url: default_base_url() }
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MatrixToml {
    pub homeserver: String,
    #[serde(default)]
    pub prefixes: HashMap<String, String>,
}

/// A mautrix (bridgev2) bridge whose provisioning API sieve drives for logins.
#[derive(Debug, Clone, Deserialize, PartialEq)]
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
fn default_db() -> String {
    "sieve.db".into()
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
fn default_google_auth_url() -> String {
    "https://accounts.google.com/o/oauth2/v2/auth".into()
}
fn default_google_token_url() -> String {
    "https://oauth2.googleapis.com/token".into()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Secrets {
    pub anthropic_api_key: Option<String>,
    pub google_client_secret: Option<String>,
    pub matrix_registration_token: Option<String>,
    pub bridge_secret: Option<String>,
}

impl Config {
    pub fn load(path: impl AsRef<Path>) -> anyhow::Result<Config> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;
        Self::parse(&text).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))
    }

    pub fn parse(toml_text: &str) -> anyhow::Result<Config> {
        let c: Config = toml::from_str(toml_text)?;
        if c.auth.google.is_some() && c.public_url.is_none() {
            anyhow::bail!("[auth.google] needs public_url (Google redirects back to {{public_url}}/v1/auth/google/callback)");
        }
        if !c.bridges.is_empty() && c.matrix.is_none() {
            anyhow::bail!("[[bridges]] need [matrix]: bridged chats reach sieve through the Matrix homeserver");
        }
        Ok(c)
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
        Ok(Secrets { anthropic_api_key: get("ANTHROPIC_API_KEY"), google_client_secret, matrix_registration_token, bridge_secret })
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
        assert_eq!((c.listen.as_str(), c.db_path.as_str(), c.hidden_retention_days), ("127.0.0.1:8787", "sieve.db", 14));
        assert_eq!(c.ai, AiConfig::default());
        assert!(c.matrix.is_none() && c.bridges.is_empty() && c.auth.google.is_none());
        assert!(c.auth.registration, "sign-up is open by default");
        assert_eq!(c.web_root, None, "web app is off unless configured");
        let s = c.secrets(env(&[])).unwrap();
        assert_eq!(s, Secrets { anthropic_api_key: None, google_client_secret: None, matrix_registration_token: None, bridge_secret: None });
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
        assert!(c.secrets(env(&[])).is_err(), "registration token required");
        assert_eq!(c.secrets(env(&[("SIEVE_MATRIX_REGISTRATION_TOKEN", "r")])).unwrap().matrix_registration_token.as_deref(), Some("r"));

        let with_bridge = format!("{base}[[bridges]]\nnetwork = \"whatsapp\"\nname = \"WhatsApp\"\nurl = \"http://wa:29318\"\n");
        let c = Config::parse(&with_bridge).unwrap();
        assert!(c.secrets(env(&[("SIEVE_MATRIX_REGISTRATION_TOKEN", "r")])).is_err(), "bridge secret required");
        assert!(c.secrets(env(&[("SIEVE_MATRIX_REGISTRATION_TOKEN", "r"), ("SIEVE_BRIDGE_SECRET", "short")])).is_err());
        let s = c.secrets(env(&[("SIEVE_MATRIX_REGISTRATION_TOKEN", "r"), ("SIEVE_BRIDGE_SECRET", "0123456789abcdef")])).unwrap();
        assert_eq!(s.bridge_secret.as_deref(), Some("0123456789abcdef"));
        assert!(Config::parse("[[bridges]]\nnetwork = \"w\"\nname = \"W\"\nurl = \"http://w\"").is_err(), "bridges without matrix");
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
