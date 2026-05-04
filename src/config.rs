use crate::error::{MhqError, Result};
use crate::subscription::SubscriptionMeta;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::PathBuf;

pub const DEFAULT_API: &str = "http://127.0.0.1:9090";

pub struct Config {
    pub api: String,
    pub secret: Option<String>,
    pub default_group: Option<String>,
    pub mihomo_config_path: Option<PathBuf>,
    pub regions: HashMap<String, Vec<String>>,
    pub rule_aliases: HashMap<String, String>,
    pub subscription: SubscriptionMeta,
}

#[derive(Serialize, Deserialize, Default, Debug)]
pub struct ConfigFile {
    pub api: Option<String>,
    pub secret: Option<String>,
    pub default_group: Option<String>,
    pub mihomo_config_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub regions: HashMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub rule_aliases: HashMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription: Option<SubscriptionMeta>,
}

#[derive(Deserialize)]
struct MihomoshConfig {
    #[serde(rename = "mihomo-api")]
    api: Option<String>,
    #[serde(rename = "mihomo-secret")]
    secret: Option<String>,
    #[serde(rename = "mihomo-path")]
    mihomo_path: Option<PathBuf>,
}

impl Config {
    /// Load configuration with priority:
    /// CLI flags (already merged with env by clap) > mhq config.toml > mihomosh config (auto-detect) > defaults.
    pub fn load(cli: &crate::cli::Cli) -> Result<Self> {
        let mut cfg = Self {
            api: DEFAULT_API.to_string(),
            secret: None,
            default_group: None,
            mihomo_config_path: None,
            regions: HashMap::new(),
            rule_aliases: HashMap::new(),
            subscription: SubscriptionMeta::default(),
        };

        // Layer: auto-detect mihomosh config (lowest precedence beyond defaults).
        if let Some(path) = mihomosh_config_path() {
            if let Ok(text) = fs::read_to_string(&path) {
                if let Ok(mh) = serde_yaml::from_str::<MihomoshConfig>(&text) {
                    if let Some(api) = mh.api {
                        cfg.api = api;
                    }
                    if mh.secret.is_some() {
                        cfg.secret = mh.secret;
                    }
                    if mh.mihomo_path.is_some() {
                        cfg.mihomo_config_path = mh.mihomo_path;
                    }
                }
            }
        }

        // Layer: ~/.config/mhq/config.toml
        if let Some(path) = mhq_config_path() {
            if let Ok(text) = fs::read_to_string(&path) {
                let f: ConfigFile = toml::from_str(&text)?;
                if let Some(api) = f.api {
                    cfg.api = api;
                }
                if f.secret.is_some() {
                    cfg.secret = f.secret;
                }
                if f.default_group.is_some() {
                    cfg.default_group = f.default_group;
                }
                if f.mihomo_config_path.is_some() {
                    cfg.mihomo_config_path = f.mihomo_config_path;
                }
                if !f.regions.is_empty() {
                    cfg.regions = f.regions;
                }
                if !f.rule_aliases.is_empty() {
                    cfg.rule_aliases = f.rule_aliases;
                }
                if let Some(s) = f.subscription {
                    cfg.subscription = s;
                }
            }
        }

        // Layer: CLI flags (clap already merged env vars into these).
        if let Some(api) = &cli.api {
            cfg.api = api.clone();
        }
        if cli.secret.is_some() {
            cfg.secret = cli.secret.clone();
        }
        if cli.group.is_some() {
            cfg.default_group = cli.group.clone();
        }

        Ok(cfg)
    }

    /// Resolve the default proxy-group, parsing mihomo config.yaml's MATCH rule
    /// as the last fallback. Caches the result.
    pub fn resolve_default_group(&mut self) -> Result<String> {
        if let Some(g) = &self.default_group {
            return Ok(g.clone());
        }

        let path = match self.mihomo_config_path.clone() {
            Some(p) => p,
            None => find_mihomo_config().ok_or_else(|| {
                MhqError::Config(
                    "no default_group set and could not find mihomo config.yaml; \
                     pass --group or set default_group in ~/.config/mhq/config.toml"
                        .into(),
                )
            })?,
        };

        let text = fs::read_to_string(&path)?;
        let group = extract_match_group(&text).ok_or_else(|| {
            MhqError::Config(format!(
                "no MATCH rule found in {}; pass --group",
                path.display()
            ))
        })?;

        self.default_group = Some(group.clone());
        Ok(group)
    }
}

fn extract_match_group(yaml_text: &str) -> Option<String> {
    let re = regex::Regex::new(r"(?m)^\s*-\s+MATCH\s*,\s*(.+?)\s*$").ok()?;
    let mut last = None;
    for cap in re.captures_iter(yaml_text) {
        last = Some(cap[1].trim().to_string());
    }
    last
}

fn home_dir() -> Option<PathBuf> {
    env::var("HOME")
        .or_else(|_| env::var("USERPROFILE"))
        .ok()
        .map(PathBuf::from)
}

pub fn mhq_config_path() -> Option<PathBuf> {
    mhq_config_dir().map(|d| d.join("config.toml"))
}

/// `~/.config/mhq/custom-rules.yaml` (or %APPDATA%\mhq\... on Windows).
/// User's custom rules — survives subscription refresh via override::inject_into_config.
pub fn mhq_custom_rules_path() -> Option<PathBuf> {
    mhq_config_dir().map(|d| d.join("custom-rules.yaml"))
}

/// Update the `[subscription]` table of `~/.config/mhq/config.toml` in-place.
/// Reads the current file (or starts from defaults), updates the subscription
/// section, writes atomically. Other sections are preserved.
pub fn save_subscription_meta(meta: &SubscriptionMeta) -> Result<()> {
    let path = mhq_config_path()
        .ok_or_else(|| MhqError::Config("could not determine config.toml path".into()))?;

    let mut f: ConfigFile = if path.exists() {
        let text = fs::read_to_string(&path)?;
        toml::from_str(&text).unwrap_or_default()
    } else {
        ConfigFile::default()
    };

    f.subscription = Some(meta.clone());

    let body = toml::to_string_pretty(&f)
        .map_err(|e| MhqError::Config(format!("toml serialize failed: {}", e)))?;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("toml.mhqtmp");
    fs::write(&tmp, body)?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

fn mhq_config_dir() -> Option<PathBuf> {
    // mhq uses XDG-style config on all platforms (~/.config/mhq/) for consistency.
    let base = if cfg!(target_os = "windows") {
        env::var("APPDATA").ok().map(PathBuf::from)?
    } else {
        env::var("XDG_CONFIG_HOME")
            .ok()
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir().unwrap_or_default().join(".config"))
    };
    Some(base.join("mhq"))
}

/// Resolve mihomo config.yaml path: explicit `mihomo_config_path` > auto-detect.
pub fn resolve_mihomo_config_path(cfg: &Config) -> Option<PathBuf> {
    cfg.mihomo_config_path
        .clone()
        .or_else(find_mihomo_config)
}

fn mihomosh_config_path() -> Option<PathBuf> {
    let base = if cfg!(target_os = "macos") {
        home_dir()?.join("Library/Application Support")
    } else if cfg!(target_os = "windows") {
        env::var("APPDATA").ok().map(PathBuf::from)?
    } else {
        env::var("XDG_CONFIG_HOME")
            .ok()
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir().unwrap_or_default().join(".config"))
    };
    Some(
        base.join("io.github.SamuNatsu.mihomosh")
            .join("config.yaml"),
    )
}

pub fn find_mihomo_config() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = vec![];
    if cfg!(target_os = "macos") {
        candidates.push("/opt/homebrew/etc/mihomo/config.yaml".into());
        candidates.push("/usr/local/etc/mihomo/config.yaml".into());
    } else if cfg!(target_os = "linux") {
        candidates.push("/etc/mihomo/config.yaml".into());
    }
    if let Some(h) = home_dir() {
        candidates.push(h.join(".config/mihomo/config.yaml"));
    }
    candidates.into_iter().find(|p| p.exists())
}

pub const DEFAULT_TEMPLATE: &str = r#"# mhq config — https://github.com/al4danim/mhq

# mihomo external-controller URL (default: http://127.0.0.1:9090)
# api = "http://127.0.0.1:9091"

# mihomo API secret (omit if you didn't set one)
# secret = "your-secret"

# Proxy-group to switch within. If unset, mhq parses your mihomo config.yaml
# for the last `MATCH,<group>` rule and uses that.
# default_group = "Proxy"

# Path to your mihomo config.yaml (only needed if mhq can't auto-locate it).
# mihomo_config_path = "/opt/homebrew/etc/mihomo/config.yaml"

# Custom region mappings, for airports using English/emoji node names.
# Built-in: sg=["新加坡"], hk=["香港"], us=["美国","美利坚"], etc.
# [regions]
# sg = ["Singapore", "🇸🇬", "新加坡"]
# us = ["United States", "USA", "美国"]
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_last_match_rule() {
        let yaml = r#"
rules:
- DOMAIN,a.com,DIRECT
- GEOIP,CN,DIRECT
- MATCH,北极云44s4
"#;
        assert_eq!(extract_match_group(yaml).as_deref(), Some("北极云44s4"));
    }

    #[test]
    fn extracts_last_when_multiple() {
        let yaml = "- MATCH,Foo\n- MATCH,Bar\n";
        assert_eq!(extract_match_group(yaml).as_deref(), Some("Bar"));
    }

    #[test]
    fn returns_none_when_no_match() {
        let yaml = "- DOMAIN,a.com,DIRECT\n";
        assert_eq!(extract_match_group(yaml), None);
    }
}
