//! Subscription orchestration (v0.2-beta.3).
//!
//! mhq treats each "subscription" as a mihomo `proxy-provider`. Adding/removing
//! a subscription = editing the `proxy-providers:` section of mihomo config.yaml.
//! Mihomo handles the actual HTTP fetching, caching, and refresh schedule.
//!
//! `adopt-rules` is the one place mhq pulls a subscription URL itself: it fetches
//! the airport's full yaml and extracts the `rules:` section to use as the base
//! ruleset, which is then merged with mhq's custom-rules.yaml on every reload.

use crate::error::{MhqError, Result};
use serde::{Deserialize, Serialize};
use std::time::Duration;

const DEFAULT_USER_AGENT: &str = "clash-verge/v2.0.0";
const FETCH_TIMEOUT_SECS: u64 = 30;

/// Persisted in `~/.config/mhq/config.toml` under `[subscription]`.
#[derive(Serialize, Deserialize, Debug, Default, Clone)]
pub struct SubscriptionMeta {
    /// Name of the last `mhq sub adopt-rules <name>` call.
    #[serde(default)]
    pub last_adopted: Option<String>,
    /// User-agent override (some airports require Clash UA).
    #[serde(default)]
    pub user_agent: Option<String>,
    /// ISO-8601 string of when adopt-rules ran last.
    #[serde(default)]
    pub last_update: Option<String>,
}

/// Fetch a subscription URL and return the body text (yaml).
pub fn fetch_yaml(url: &str, user_agent: Option<&str>) -> Result<String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(FETCH_TIMEOUT_SECS))
        .build();
    let ua = user_agent.unwrap_or(DEFAULT_USER_AGENT);
    let resp = agent.get(url).set("User-Agent", ua).call().map_err(|e| {
        MhqError::Network(format!("subscription fetch failed: {}", e))
    })?;
    let body = resp.into_string()?;
    if body.is_empty() {
        return Err(MhqError::Network("subscription returned empty body".into()));
    }
    if !body.contains("proxies:") && !body.contains("rules:") {
        return Err(MhqError::Network(
            "subscription body doesn't look like a Clash/mihomo yaml \
             (no `proxies:` or `rules:` section)"
                .into(),
        ));
    }
    Ok(body)
}

/// Extract the `rules:` section body from a subscription yaml. Returns the
/// text *between* the `rules:` line and the next top-level key (or EOF).
/// Lines are returned as-is (caller may re-indent).
pub fn extract_rules_section(yaml_text: &str) -> Result<String> {
    let lines: Vec<&str> = yaml_text.lines().collect();
    let start = lines
        .iter()
        .position(|l| {
            let t = l.trim_end();
            !l.starts_with(' ') && !l.starts_with('\t') && (t == "rules:" || t.starts_with("rules: "))
        })
        .ok_or_else(|| MhqError::Override("subscription yaml has no `rules:` section".into()))?;

    let mut end = lines.len();
    for (i, l) in lines.iter().enumerate().skip(start + 1) {
        let trimmed = l.trim_end();
        if trimmed.is_empty() {
            continue;
        }
        if !l.starts_with(' ') && !l.starts_with('\t') && !trimmed.starts_with('#')
            && trimmed.contains(':')
        {
            end = i;
            break;
        }
    }

    let mut body = String::new();
    for l in &lines[start + 1..end] {
        body.push_str(l);
        body.push('\n');
    }
    Ok(body)
}

/// Mask a subscription URL for display (preserve scheme/host/path, mask token).
pub fn mask_url(url: &str) -> String {
    // Find token=... and mask middle.
    let re = regex::Regex::new(r"(token=)([^&]+)").unwrap();
    re.replace_all(url, |caps: &regex::Captures| {
        let key = &caps[1];
        let val = &caps[2];
        if val.len() <= 8 {
            format!("{}****", key)
        } else {
            let head: String = val.chars().take(4).collect();
            let tail: String = val.chars().rev().take(4).collect::<String>().chars().rev().collect();
            format!("{}{}****{}", key, head, tail)
        }
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_rules_basic() {
        let yaml = "proxies:\n  - {name: a}\nrules:\n  - DOMAIN-SUFFIX,a.com,DIRECT\n  - MATCH,Proxy\n";
        let body = extract_rules_section(yaml).unwrap();
        assert!(body.contains("DOMAIN-SUFFIX,a.com,DIRECT"));
        assert!(body.contains("MATCH,Proxy"));
    }

    #[test]
    fn extract_rules_handles_top_level_after() {
        let yaml = "rules:\n  - MATCH,Proxy\nlog-level: info\n";
        let body = extract_rules_section(yaml).unwrap();
        assert!(body.contains("MATCH,Proxy"));
        assert!(!body.contains("log-level"));
    }

    #[test]
    fn extract_rules_errors_when_missing() {
        let yaml = "proxies:\n  - {name: a}\n";
        assert!(extract_rules_section(yaml).is_err());
    }

    #[test]
    fn mask_url_preserves_short_part() {
        let masked = mask_url("https://example.com/sub?token=abcdef0123456789xyz");
        assert!(masked.contains("token=abcd****"));
        assert!(masked.contains("9xyz"));
        assert!(!masked.contains("0123456789"));
    }

    #[test]
    fn mask_url_short_token() {
        let masked = mask_url("https://x.com/?token=abc");
        assert!(masked.contains("token=****"));
    }

    #[test]
    fn mask_url_no_token_unchanged() {
        let url = "https://example.com/sub";
        assert_eq!(mask_url(url), url);
    }
}
