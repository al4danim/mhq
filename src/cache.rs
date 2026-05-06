//! Last-list cache for picker (`mhq <region> --list` → `mhq <region> N`).
//!
//! Stores the last `--list` or `mhq test` result so the user can pick by index.
//! Cache is overwritten on every list/test call — index semantics are ephemeral.

use crate::error::{MhqError, Result};
use crate::proxy::DelayResult;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct CachedEntry {
    pub index: usize,
    pub node: String,
    pub delay_ms: Option<u32>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct CachedList {
    pub timestamp: u64, // unix epoch seconds
    pub group: String,
    #[serde(default)]
    pub region_abbr: Option<String>,
    pub filter: Option<String>,
    pub results: Vec<CachedEntry>,
}

/// Resolve the cache file path. Cross-platform:
/// - macOS:   `~/Library/Caches/mhq/last-list.json`
/// - Linux:   `${XDG_CACHE_HOME:-~/.cache}/mhq/last-list.json`
/// - Windows: `%LOCALAPPDATA%\mhq\Cache\last-list.json`
pub fn cache_path() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        let home = std::env::var_os("HOME")?;
        Some(PathBuf::from(home).join("Library/Caches/mhq/last-list.json"))
    } else if cfg!(target_os = "windows") {
        let appdata = std::env::var_os("LOCALAPPDATA")?;
        Some(PathBuf::from(appdata).join("mhq").join("Cache").join("last-list.json"))
    } else {
        // Linux / BSD / others: XDG_CACHE_HOME
        if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME") {
            Some(PathBuf::from(xdg).join("mhq/last-list.json"))
        } else {
            let home = std::env::var_os("HOME")?;
            Some(PathBuf::from(home).join(".cache/mhq/last-list.json"))
        }
    }
}

/// Build a CachedList from latency test results. Index starts at 1 (user-facing).
pub fn build(
    group: &str,
    region_abbr: Option<&str>,
    filter: Option<&str>,
    results: &[DelayResult],
) -> CachedList {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    CachedList {
        timestamp,
        group: group.to_string(),
        region_abbr: region_abbr.map(|s| s.to_string()),
        filter: filter.map(|s| s.to_string()),
        results: results
            .iter()
            .enumerate()
            .map(|(i, r)| CachedEntry {
                index: i + 1,
                node: r.node.clone(),
                delay_ms: r.delay,
            })
            .collect(),
    }
}

/// Persist cache to disk (creates parent dir if missing). Atomic via tmp+rename.
pub fn save(cached: &CachedList) -> Result<()> {
    let path = cache_path()
        .ok_or_else(|| MhqError::Cache("could not determine cache path".into()))?;

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let json = serde_json::to_string_pretty(cached)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// Load cache from disk. Returns `Cache` error with helpful hint if missing.
pub fn load() -> Result<CachedList> {
    let path = cache_path()
        .ok_or_else(|| MhqError::Cache("could not determine cache path".into()))?;

    if !path.exists() {
        return Err(MhqError::Cache(format!(
            "no list cache; run `mhq <region> --list` or `mhq test` first ({})",
            path.display()
        )));
    }

    let content = std::fs::read_to_string(&path)?;
    let cached: CachedList = serde_json::from_str(&content)?;
    Ok(cached)
}

/// Format relative age: "12s ago", "5m ago", "3h ago", "2d ago".
pub fn format_age(timestamp: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let delta = now.saturating_sub(timestamp);

    if delta < 60 {
        format!("{}s ago", delta)
    } else if delta < 3600 {
        format!("{}m ago", delta / 60)
    } else if delta < 86400 {
        format!("{}h ago", delta / 3600)
    } else {
        format!("{}d ago", delta / 86400)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_assigns_1_based_index() {
        let results = vec![
            DelayResult { node: "a".into(), delay: Some(100) },
            DelayResult { node: "b".into(), delay: Some(200) },
        ];
        let cached = build("g", None, None, &results);
        assert_eq!(cached.results[0].index, 1);
        assert_eq!(cached.results[1].index, 2);
    }

    #[test]
    fn build_preserves_order() {
        let results = vec![
            DelayResult { node: "fast".into(), delay: Some(50) },
            DelayResult { node: "slow".into(), delay: Some(500) },
        ];
        let cached = build("g", None, None, &results);
        assert_eq!(cached.results[0].node, "fast");
        assert_eq!(cached.results[1].node, "slow");
    }

    #[test]
    fn build_stores_region_abbr() {
        let results = vec![DelayResult { node: "x".into(), delay: None }];
        let cached = build("g", Some("sg"), None, &results);
        assert_eq!(cached.region_abbr.as_deref(), Some("sg"));
    }

    #[test]
    fn format_age_buckets() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert!(format_age(now).ends_with("s ago"));
        assert!(format_age(now.saturating_sub(120)).contains("2m"));
        assert!(format_age(now.saturating_sub(7200)).contains("2h"));
    }

    #[test]
    fn cache_path_returns_some_with_home() {
        // On all supported test platforms HOME (or LOCALAPPDATA) should be set.
        assert!(cache_path().is_some());
    }
}
