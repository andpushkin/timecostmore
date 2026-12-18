//! `sieve.toml` + secrets from the environment.

use crate::connectors::matrix::MatrixConfig;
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
    #[serde(default)]
    pub ai: AiConfig,
    pub matrix: Option<MatrixToml>,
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
    pub user_id: String,
    #[serde(default)]
    pub prefixes: HashMap<String, String>,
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

#[derive(Debug, Clone, PartialEq)]
pub struct Secrets {
    pub api_token: String,
    pub ingest_token: String,
    pub anthropic_api_key: Option<String>,
    pub matrix_access_token: Option<String>,
}

impl Config {
    pub fn load(path: impl AsRef<Path>) -> anyhow::Result<Config> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;
        Self::parse(&text).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))
    }

    pub fn parse(toml_text: &str) -> anyhow::Result<Config> {
        Ok(toml::from_str(toml_text)?)
    }

    /// `env` is injected for testability; production passes `|k| std::env::var(k).ok()`.
    pub fn secrets(&self, env: impl Fn(&str) -> Option<String>) -> anyhow::Result<Secrets> {
        let get = |k: &str| env(k).map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
        let require = |k: &str| get(k).ok_or_else(|| anyhow::anyhow!("environment variable {k} must be set"));
        let api_token = require("SIEVE_API_TOKEN")?;
        let ingest_token = require("SIEVE_INGEST_TOKEN")?;
        if api_token == ingest_token {
            anyhow::bail!("SIEVE_API_TOKEN and SIEVE_INGEST_TOKEN must differ (forwarders must not read the inbox)");
        }
        let matrix_access_token = match self.matrix {
            Some(_) => Some(require("SIEVE_MATRIX_ACCESS_TOKEN")?),
            None => None,
        };
        Ok(Secrets { api_token, ingest_token, anthropic_api_key: get("ANTHROPIC_API_KEY"), matrix_access_token })
    }

    /// Matrix connector settings with default bridge prefixes merged with overrides.
    pub fn matrix_config(&self, access_token: String) -> Option<MatrixConfig> {
        let m = self.matrix.as_ref()?;
        let mut prefixes = crate::connectors::matrix::default_prefixes();
        for (prefix, network) in &m.prefixes {
            match prefixes.iter_mut().find(|(p, _)| p == prefix) {
                Some(entry) => entry.1 = network.clone(),
                None => prefixes.push((prefix.clone(), network.clone())),
            }
        }
        // Longest prefix first so specific overrides beat general ones.
        prefixes.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        Some(MatrixConfig { homeserver: m.homeserver.clone(), user_id: m.user_id.clone(), access_token, prefixes })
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
        assert_eq!(c.matrix.as_ref().unwrap().user_id, "@me:example.com");
    }

    #[test]
    fn empty_config_uses_defaults() {
        let c = Config::parse("").unwrap();
        assert_eq!((c.listen.as_str(), c.db_path.as_str(), c.hidden_retention_days), ("127.0.0.1:8787", "sieve.db", 14));
        assert_eq!(c.ai, AiConfig::default());
        assert!(c.matrix.is_none());
        assert_eq!(c.web_root, None, "web app is off unless configured");
    }

    #[test]
    fn web_root_is_configurable() {
        let c = Config::parse("web_root = \"/srv/web\"").unwrap();
        assert_eq!(c.web_root.as_deref(), Some("/srv/web"));
    }

    #[test]
    fn typo_in_config_is_an_error() {
        assert!(Config::parse("listne = \"0.0.0.0:1\"").is_err());
    }

    #[test]
    fn secrets_require_tokens() {
        let c = Config::parse("").unwrap();
        assert!(c.secrets(env(&[])).is_err());
        assert!(c.secrets(env(&[("SIEVE_API_TOKEN", "a")])).is_err());
        assert!(c.secrets(env(&[("SIEVE_API_TOKEN", "same"), ("SIEVE_INGEST_TOKEN", "same")])).is_err(), "tokens must differ");
        let s = c.secrets(env(&[("SIEVE_API_TOKEN", "a"), ("SIEVE_INGEST_TOKEN", "b"), ("ANTHROPIC_API_KEY", "")])).unwrap();
        assert_eq!(s.anthropic_api_key, None, "empty key counts as unset");
    }

    #[test]
    fn matrix_needs_access_token() {
        let c = Config::parse("[matrix]\nhomeserver = \"http://h\"\nuser_id = \"@me:h\"").unwrap();
        assert!(c.secrets(env(&[("SIEVE_API_TOKEN", "a"), ("SIEVE_INGEST_TOKEN", "b")])).is_err());
        let s = c
            .secrets(env(&[("SIEVE_API_TOKEN", "a"), ("SIEVE_INGEST_TOKEN", "b"), ("SIEVE_MATRIX_ACCESS_TOKEN", "m")]))
            .unwrap();
        assert_eq!(s.matrix_access_token.as_deref(), Some("m"));
    }

    #[test]
    fn prefix_overrides_merge_with_defaults() {
        let c = Config::parse("[matrix]\nhomeserver = \"http://h\"\nuser_id = \"@me:h\"\n[matrix.prefixes]\n\"wa_\" = \"whatsapp\"\n\"telegram_\" = \"tg\"").unwrap();
        let m = c.matrix_config("tok".into()).unwrap();
        let get = |p: &str| m.prefixes.iter().find(|(a, _)| a == p).map(|(_, n)| n.as_str());
        assert_eq!(get("wa_"), Some("whatsapp"));
        assert_eq!(get("telegram_"), Some("tg"), "override wins");
        assert_eq!(get("signal_"), Some("signal"), "defaults kept");
        assert_eq!(m.access_token, "tok");
    }
}
