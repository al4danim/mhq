use crate::api::{MihomoClient, ProxyInfo};
use crate::cache;
use crate::cli::{RuleAction, SubAction};
use crate::config::{Config, save_subscription_meta};
use crate::error::{MhqError, Result};
use crate::overrides::{self, CustomRule, ProviderEntry};
use crate::proxy::DelayResult;
use crate::subscription;
use crate::{output, proxy, region};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn default_action(client: &MihomoClient, cfg: &mut Config, json: bool) -> Result<()> {
    now(client, cfg, json)?;
    ip(client, json)?;
    Ok(())
}

fn now(client: &MihomoClient, cfg: &mut Config, json: bool) -> Result<()> {
    let group = cfg.resolve_default_group()?;
    let info = client.get_proxy(&group)?;
    let node = info.now.unwrap_or_else(|| "-".to_string());
    output::print_now(&group, &node, json);
    Ok(())
}

fn ip(client: &MihomoClient, json: bool) -> Result<()> {
    let addr = client.get_outbound_ip()?;
    output::print_ip(&addr, json);
    Ok(())
}

pub fn region(
    client: &MihomoClient,
    cfg: &mut Config,
    abbr: &str,
    index: Option<usize>,
    test: bool,
    filter: Option<&str>,
    json: bool,
) -> Result<()> {
    let keywords = region::resolve(abbr, &cfg.regions).ok_or_else(|| {
        MhqError::Config(format!(
            "unknown region '{}'. \
             Built-in: sg/hk/jp/us/tw/kr/de/uk/au/ru/fr/nl/ca/tr/in/vn/th/my/ph/mo. \
             Or define under [regions] in ~/.config/mhq/config.toml.",
            abbr
        ))
    })?;

    if let Some(n) = index {
        return region_pick(client, cfg, abbr, n, json);
    }
    region_list(client, cfg, abbr, &keywords, filter, test, json)
}

/// DFS expand `root` group to all leaf node names, in subscription order.
/// A node is a group if its `all` list is non-empty; everything else is a leaf.
/// `visited_groups` prevents infinite loops when groups reference each other.
/// DFS preserves subscription order: each sub-group's nodes appear in full
/// before moving to the next sibling in the parent group.
pub fn expand_to_leaves(all_proxies: &HashMap<String, ProxyInfo>, root: &str) -> Vec<String> {
    let mut leaves: Vec<String> = Vec::new();
    let mut seen_leaves: HashSet<String> = HashSet::new();
    let mut visited_groups: HashSet<String> = HashSet::new();
    visited_groups.insert(root.to_string());
    expand_group(all_proxies, root, &mut leaves, &mut seen_leaves, &mut visited_groups);
    leaves
}

fn expand_group(
    all_proxies: &HashMap<String, ProxyInfo>,
    group: &str,
    leaves: &mut Vec<String>,
    seen_leaves: &mut HashSet<String>,
    visited_groups: &mut HashSet<String>,
) {
    let members = match all_proxies.get(group).and_then(|g| g.all.as_ref()) {
        Some(m) => m.clone(),
        None => return,
    };
    for name in members {
        let is_group = all_proxies
            .get(&name)
            .and_then(|p| p.all.as_ref())
            .map_or(false, |v| !v.is_empty());
        if is_group {
            if visited_groups.insert(name.clone()) {
                expand_group(all_proxies, &name, leaves, seen_leaves, visited_groups);
            }
        } else if seen_leaves.insert(name.clone()) {
            leaves.push(name);
        }
    }
}

fn region_list(
    client: &MihomoClient,
    cfg: &mut Config,
    abbr: &str,
    keywords: &[String],
    filter: Option<&str>,
    with_test: bool,
    json: bool,
) -> Result<()> {
    let group = cfg.resolve_default_group()?;
    let all_proxies = client.list_all_proxies()?;

    // Validate that the default group exists and has members.
    all_proxies
        .get(&group)
        .and_then(|g| g.all.as_ref())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| MhqError::Config(format!("group '{}' has no members", group)))?;

    // Recursively expand all sub-groups to leaf nodes, preserving order.
    let leaves = expand_to_leaves(&all_proxies, &group);

    // Region keyword filter (any-match).
    let mut candidates: Vec<String> = leaves
        .into_iter()
        .filter(|n| keywords.iter().any(|kw| n.contains(kw)))
        .collect();

    // Optional --filter substring.
    if let Some(f) = filter {
        candidates.retain(|n| n.contains(f));
    }

    if candidates.is_empty() {
        return Err(MhqError::NoNodesFound(format!(
            "no nodes in group '{}' match keywords {:?}{}",
            group,
            keywords,
            filter.map(|f| format!(" + filter '{}'", f)).unwrap_or_default()
        )));
    }

    let results: Vec<DelayResult> = if with_test {
        let mut r = proxy::test_nodes(client, &candidates);
        r.sort_by(|a, b| match (a.delay, b.delay) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        });
        r
    } else {
        // Preserve subscription order, no latency probe.
        candidates
            .into_iter()
            .map(|node| DelayResult { node, delay: None })
            .collect()
    };

    let cached = cache::build(&group, Some(abbr), filter, &results);
    cache::save(&cached)?;
    output::print_list(&cached, json);
    Ok(())
}

fn region_pick(
    client: &MihomoClient,
    cfg: &mut Config,
    abbr: &str,
    index: usize,
    json: bool,
) -> Result<()> {
    let cached = cache::load()?;
    let current_group = cfg.resolve_default_group()?;

    if cached.group != current_group {
        return Err(MhqError::Cache(format!(
            "cache was for group '{}', current is '{}'; re-run `mhq region {}`",
            cached.group, current_group, abbr
        )));
    }

    if cached.region_abbr.as_deref() != Some(abbr) {
        let prev = cached.region_abbr.as_deref().unwrap_or("(unknown)");
        return Err(MhqError::Cache(format!(
            "cache was for region '{}', request is '{}'; re-run `mhq region {}`",
            prev, abbr, abbr
        )));
    }

    if index == 0 {
        return Err(MhqError::Cache("pick index must be 1-based".into()));
    }
    let entry = cached.results.get(index - 1).ok_or_else(|| {
        MhqError::Cache(format!(
            "index {} out of range (cache has {} entries)",
            index,
            cached.results.len()
        ))
    })?;

    client.put_proxy(&current_group, &entry.node)?;
    let after = client.get_proxy(&current_group)?;
    if after.now.as_deref() != Some(entry.node.as_str()) {
        return Err(MhqError::SwitchFailed(format!(
            "after PUT, now={:?} != '{}'",
            after.now, entry.node
        )));
    }

    output::print_pick(&cached, entry, json);
    Ok(())
}

// ============================================================================
// Rule management (v0.2)
// ============================================================================

pub fn rule(client: &MihomoClient, cfg: &mut Config, action: RuleAction, json: bool) -> Result<()> {
    match action {
        RuleAction::List { limit, target } => rule_list(client, cfg, limit, target.as_deref(), json),
        RuleAction::Add { pattern, target, kind } => rule_add(cfg, &pattern, &target, &kind, json),
        RuleAction::Rm { pattern } => rule_rm(&pattern, json),
        RuleAction::Reload => rule_reload(client, cfg, json),
        RuleAction::Snapshot => rule_snapshot(cfg, json),
    }
}

fn rule_list(
    client: &MihomoClient,
    cfg: &mut Config,
    limit: usize,
    target_filter: Option<&str>,
    json: bool,
) -> Result<()> {
    let rules = client.get_rules()?;
    // Resolve filter to a target group name (so users can pass alias).
    let resolved_filter = match target_filter {
        Some(t) => Some(resolve_target(cfg, t)?),
        None => None,
    };
    output::print_rules(&rules, limit, resolved_filter.as_deref(), json);
    Ok(())
}

fn rule_add(
    cfg: &Config,
    pattern: &str,
    target: &str,
    kind: &str,
    json: bool,
) -> Result<()> {
    let resolved_target = resolve_target(cfg, target)?;
    let (rule_type, options) = kind_to_yaml(kind, pattern);

    let rule = CustomRule {
        kind: rule_type,
        payload: pattern.to_string(),
        target: resolved_target.clone(),
        options,
    };
    overrides::add_rule(rule.clone())?;
    output::print_rule_added(&rule, json);
    Ok(())
}

fn rule_rm(pattern: &str, json: bool) -> Result<()> {
    let count = overrides::remove_rule(pattern)?;
    if count == 0 {
        return Err(MhqError::Config(format!(
            "no custom rule with pattern '{}'",
            pattern
        )));
    }
    output::print_rule_removed(pattern, count, json);
    Ok(())
}

fn rule_reload(client: &MihomoClient, cfg: &Config, json: bool) -> Result<()> {
    let path = overrides::require_config_path(cfg)?;

    // 1. inject (with backup)
    overrides::inject_into_config(&path)?;

    // 2. ask mihomo to reload — on failure, restore latest backup and re-raise.
    if let Err(e) = client.reload_config(&path) {
        match overrides::restore_latest_backup(&path) {
            Ok(restored) => {
                return Err(MhqError::Override(format!(
                    "mihomo reload failed ({}); restored config from {}",
                    e, restored.display()
                )));
            }
            Err(restore_err) => {
                return Err(MhqError::Override(format!(
                    "mihomo reload failed ({}); restore also failed ({}); \
                     manual recovery needed at {}",
                    e, restore_err, path.display()
                )));
            }
        }
    }

    output::print_rule_reload_ok(&path, json);
    Ok(())
}

fn rule_snapshot(cfg: &Config, json: bool) -> Result<()> {
    let path = overrides::require_config_path(cfg)?;
    let backup = overrides::snapshot_config(&path)?;
    output::print_rule_snapshot_ok(&backup, json);
    Ok(())
}

/// Map `--kind` value to (mihomo TYPE string, options).
/// `ipcidr` automatically gets `no-resolve` to avoid DNS leaks.
fn kind_to_yaml(kind: &str, _pattern: &str) -> (String, Vec<String>) {
    match kind {
        "exact" => ("DOMAIN".into(), vec![]),
        "keyword" => ("DOMAIN-KEYWORD".into(), vec![]),
        "ipcidr" => ("IP-CIDR".into(), vec!["no-resolve".into()]),
        "process" => ("PROCESS-NAME".into(), vec![]),
        // "suffix" or anything else
        _ => ("DOMAIN-SUFFIX".into(), vec![]),
    }
}

/// Resolve a user-provided target string to a real mihomo group name (or DIRECT/REJECT).
///
/// Order:
/// 1. Exact match against user-defined `[rule_aliases]` in config.toml
/// 2. DIRECT / REJECT (case-insensitive)
/// 3. Fallback: return as-is (user passed full group name with emoji)
fn resolve_target(cfg: &Config, target: &str) -> Result<String> {
    // 1. User aliases
    if let Some(g) = cfg.rule_aliases.get(target) {
        return Ok(g.clone());
    }

    // 2. DIRECT / REJECT
    let upper = target.to_ascii_uppercase();
    if upper == "DIRECT" || upper == "REJECT" {
        return Ok(upper);
    }

    // 3. Already a full group name (emoji/Chinese). Trust the caller.
    //    If the target doesn't exist in mihomo's config, mihomo ignores the rule.
    Ok(target.to_string())
}

// ============================================================================
// Subscription management (v0.2-beta.3)
// ============================================================================

pub fn sub(client: &MihomoClient, cfg: &mut Config, action: SubAction, json: bool) -> Result<()> {
    match action {
        SubAction::Add { name, url, interval } => {
            sub_add(client, cfg, &name, &url, interval, json)
        }
        SubAction::List { all } => sub_list(client, cfg, all, json),
        SubAction::Rm { name } => sub_rm(client, cfg, &name, json),
        SubAction::Update { name } => sub_update(client, name.as_deref(), json),
        SubAction::AdoptRules { name } => sub_adopt_rules(client, cfg, &name, json),
        SubAction::Status => sub_status(client, cfg, json),
    }
}

fn sub_add(
    client: &MihomoClient,
    cfg: &Config,
    name: &str,
    url: &str,
    interval: u64,
    json: bool,
) -> Result<()> {
    let path = overrides::require_config_path(cfg)?;
    let entry = ProviderEntry {
        name: name.to_string(),
        url: url.to_string(),
        interval_secs: interval,
    };
    overrides::add_proxy_provider(&path, &entry)?;

    if let Err(e) = client.reload_config(&path) {
        match overrides::restore_latest_backup(&path) {
            Ok(_) => {
                return Err(MhqError::Override(format!(
                    "mihomo reload failed ({}); restored config.yaml from backup",
                    e
                )));
            }
            Err(restore_err) => {
                return Err(MhqError::Override(format!(
                    "mihomo reload failed ({}); restore also failed ({}); manual recovery needed",
                    e, restore_err
                )));
            }
        }
    }
    output::print_sub_added(name, url, interval, json);
    Ok(())
}

fn sub_list(client: &MihomoClient, cfg: &Config, all: bool, json: bool) -> Result<()> {
    let mut resp = client.list_providers()?;
    if !all {
        resp.providers.retain(|_, p| p.vehicle_type == "HTTP");
    }
    let urls = read_provider_urls(cfg).unwrap_or_default();
    output::print_sub_list(&resp, &urls, json);
    Ok(())
}

fn sub_rm(client: &MihomoClient, cfg: &Config, name: &str, json: bool) -> Result<()> {
    let path = overrides::require_config_path(cfg)?;
    let removed = overrides::remove_proxy_provider(&path, name)?;
    if !removed {
        return Err(MhqError::Config(format!(
            "no proxy-provider named '{}'",
            name
        )));
    }
    if let Err(e) = client.reload_config(&path) {
        let _ = overrides::restore_latest_backup(&path);
        return Err(MhqError::Override(format!(
            "mihomo reload failed ({}); config.yaml restored from backup",
            e
        )));
    }
    output::print_sub_removed(name, json);
    Ok(())
}

fn sub_update(client: &MihomoClient, name: Option<&str>, json: bool) -> Result<()> {
    match name {
        Some(n) => {
            client.update_provider(n)?;
            output::print_sub_updated(&[n.to_string()], json);
        }
        None => {
            let resp = client.list_providers()?;
            let names: Vec<String> = resp
                .providers
                .values()
                .filter(|p| p.vehicle_type == "HTTP")
                .map(|p| p.name.clone())
                .collect();
            for n in &names {
                let _ = client.update_provider(n);
            }
            output::print_sub_updated(&names, json);
        }
    }
    Ok(())
}

fn sub_adopt_rules(
    client: &MihomoClient,
    cfg: &mut Config,
    name: &str,
    json: bool,
) -> Result<()> {
    // 1. Find the provider URL from config.yaml.
    let path = overrides::require_config_path(cfg)?;
    let url = read_provider_url(cfg, name)?.ok_or_else(|| {
        MhqError::Config(format!(
            "no proxy-provider named '{}'; run `mhq sub list` to see available",
            name
        ))
    })?;

    // 2. Fetch the subscription yaml.
    let yaml_text = subscription::fetch_yaml(&url, cfg.subscription.user_agent.as_deref())?;

    // 3. Extract rules: section.
    let rules_body = subscription::extract_rules_section(&yaml_text)?;

    // 4. Replace rules section in mihomo config.yaml.
    overrides::replace_rules_section(&path, &rules_body)?;

    // 5. Re-inject custom rules so they survive.
    overrides::inject_into_config(&path)?;

    // 6. Reload mihomo (with auto-restore on failure).
    if let Err(e) = client.reload_config(&path) {
        let _ = overrides::restore_latest_backup(&path);
        return Err(MhqError::Override(format!(
            "mihomo reload failed ({}); config.yaml restored from backup",
            e
        )));
    }

    // 7. Persist meta.
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "0".into());
    cfg.subscription.last_adopted = Some(name.to_string());
    cfg.subscription.last_update = Some(now);
    save_subscription_meta(&cfg.subscription)?;

    output::print_sub_adopted(name, json);
    Ok(())
}

fn sub_status(client: &MihomoClient, cfg: &Config, json: bool) -> Result<()> {
    let resp = client.list_providers().ok();
    output::print_sub_status(cfg, resp.as_ref(), json);
    Ok(())
}

/// Read all `proxy-providers.<name>.url` values from mihomo config.yaml.
fn read_provider_urls(cfg: &Config) -> Result<std::collections::HashMap<String, String>> {
    let path = overrides::require_config_path(cfg)?;
    let text = fs::read_to_string(&path)?;
    let names = overrides::list_proxy_providers(&path)?;

    let mut out = std::collections::HashMap::new();
    for name in names {
        if let Some(url) = parse_provider_url(&text, &name) {
            out.insert(name, url);
        }
    }
    Ok(out)
}

fn read_provider_url(cfg: &Config, name: &str) -> Result<Option<String>> {
    let path = overrides::require_config_path(cfg)?;
    let text = fs::read_to_string(&path)?;
    Ok(parse_provider_url(&text, name))
}

/// Find `url:` value within a specific provider entry. Crude string parser
/// that matches `  <name>:\n    type: ...\n    url: "..."`.
fn parse_provider_url(text: &str, name: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let entry_pattern = format!("  {}:", name);
    let entry_start = lines
        .iter()
        .position(|l| l.trim_end() == entry_pattern || l.starts_with(&format!("{} ", entry_pattern)))?;

    for l in &lines[entry_start + 1..] {
        // Stop at next sibling entry or section end (less indentation).
        let starts_with_4_spaces = l.starts_with("    ");
        if !starts_with_4_spaces && !l.trim().is_empty() {
            return None;
        }
        let trimmed = l.trim_start();
        if let Some(rest) = trimmed.strip_prefix("url:") {
            let url = rest.trim().trim_matches('"').trim_matches('\'').to_string();
            return Some(url);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::ProxyInfo;
    use std::collections::HashMap;

    fn proxy(all: Option<Vec<&str>>) -> ProxyInfo {
        ProxyInfo {
            now: None,
            all: all.map(|v| v.into_iter().map(String::from).collect()),
            kind: String::new(),
        }
    }

    fn map(entries: &[(&str, ProxyInfo)]) -> HashMap<String, ProxyInfo> {
        entries
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    }

    #[test]
    fn single_layer_group() {
        let proxies = map(&[
            ("root", proxy(Some(vec!["SG-1", "HK-1", "SG-2"]))),
            ("SG-1", proxy(None)),
            ("HK-1", proxy(None)),
            ("SG-2", proxy(None)),
        ]);
        let leaves = expand_to_leaves(&proxies, "root");
        assert_eq!(leaves, vec!["SG-1", "HK-1", "SG-2"]);
    }

    #[test]
    fn nested_two_levels() {
        // root → [sub-A, sub-B]; sub-A → [SG-1, HK-1]; sub-B → [SG-2, SG-3]
        let proxies = map(&[
            ("root", proxy(Some(vec!["sub-A", "sub-B"]))),
            ("sub-A", proxy(Some(vec!["SG-1", "HK-1"]))),
            ("sub-B", proxy(Some(vec!["SG-2", "SG-3"]))),
            ("SG-1", proxy(None)),
            ("HK-1", proxy(None)),
            ("SG-2", proxy(None)),
            ("SG-3", proxy(None)),
        ]);
        let leaves = expand_to_leaves(&proxies, "root");
        assert_eq!(leaves, vec!["SG-1", "HK-1", "SG-2", "SG-3"]);
    }

    #[test]
    fn leaf_directly_in_root() {
        // Mix of direct leaves and sub-groups in the root.
        // DFS: DIRECT (leaf), sub-A (group → recurse → SG-1), SG-direct (leaf).
        let proxies = map(&[
            ("root", proxy(Some(vec!["DIRECT", "sub-A", "SG-direct"]))),
            ("sub-A", proxy(Some(vec!["SG-1"]))),
            ("SG-1", proxy(None)),
            ("DIRECT", proxy(None)),
            ("SG-direct", proxy(None)),
        ]);
        let leaves = expand_to_leaves(&proxies, "root");
        assert_eq!(leaves, vec!["DIRECT", "SG-1", "SG-direct"]);
    }

    #[test]
    fn cycle_between_groups() {
        // sub-A and sub-B mutually reference each other; should not loop.
        let proxies = map(&[
            ("root", proxy(Some(vec!["sub-A"]))),
            ("sub-A", proxy(Some(vec!["SG-1", "sub-B"]))),
            ("sub-B", proxy(Some(vec!["SG-2", "sub-A"]))), // back-ref to sub-A
            ("SG-1", proxy(None)),
            ("SG-2", proxy(None)),
        ]);
        let leaves = expand_to_leaves(&proxies, "root");
        assert_eq!(leaves, vec!["SG-1", "SG-2"]);
    }

    #[test]
    fn empty_group() {
        let proxies = map(&[("root", proxy(Some(vec![])))]);
        // Root has empty all — treated as having no members.
        let leaves = expand_to_leaves(&proxies, "root");
        assert!(leaves.is_empty());
    }

    #[test]
    fn unknown_root() {
        let proxies = map(&[("other", proxy(None))]);
        let leaves = expand_to_leaves(&proxies, "nonexistent");
        assert!(leaves.is_empty());
    }

    #[test]
    fn dedup_leaf_appearing_in_multiple_groups() {
        // Same node name in two sub-groups; should appear only once.
        let proxies = map(&[
            ("root", proxy(Some(vec!["sub-A", "sub-B"]))),
            ("sub-A", proxy(Some(vec!["SG-1", "SHARED"]))),
            ("sub-B", proxy(Some(vec!["SHARED", "SG-2"]))),
            ("SG-1", proxy(None)),
            ("SG-2", proxy(None)),
            ("SHARED", proxy(None)),
        ]);
        let leaves = expand_to_leaves(&proxies, "root");
        assert_eq!(leaves, vec!["SG-1", "SHARED", "SG-2"]);
    }
}

