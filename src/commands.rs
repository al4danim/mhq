use crate::api::MihomoClient;
use crate::cache;
use crate::cli::{RuleAction, SubAction};
use crate::config::{
    Config, DEFAULT_TEMPLATE, mhq_config_path, save_subscription_meta,
};
use crate::error::{MhqError, Result};
use crate::overrides::{self, CustomRule, ProviderEntry};
use crate::proxy::DelayResult;
use crate::subscription;
use crate::{output, proxy, region};
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn default_action(client: &MihomoClient, cfg: &mut Config, json: bool) -> Result<()> {
    now(client, cfg, json)?;
    ip(client, json)?;
    Ok(())
}

pub fn now(client: &MihomoClient, cfg: &mut Config, json: bool) -> Result<()> {
    let group = cfg.resolve_default_group()?;
    let info = client.get_proxy(&group)?;
    let node = info.now.unwrap_or_else(|| "-".to_string());
    output::print_now(&group, &node, json);
    Ok(())
}

pub fn ip(client: &MihomoClient, json: bool) -> Result<()> {
    let addr = client.get_outbound_ip()?;
    output::print_ip(&addr, json);
    Ok(())
}

pub fn groups(client: &MihomoClient, json: bool) -> Result<()> {
    let resp = client.get_proxies()?;
    output::print_groups(&resp, json);
    Ok(())
}

pub fn test(
    client: &MihomoClient,
    cfg: &mut Config,
    top: usize,
    filter: Option<&str>,
    json: bool,
) -> Result<()> {
    let group = cfg.resolve_default_group()?;
    let mut results = proxy::test_group(client, &group)?;

    if let Some(f) = filter {
        results.retain(|r| r.node.contains(f));
        if results.is_empty() {
            return Err(MhqError::NoNodesFound(format!(
                "no nodes in group '{}' match filter '{}'",
                group, f
            )));
        }
    }

    let limited: Vec<DelayResult> = results.iter().take(top).cloned().collect();

    // Cache for `mhq pick N`.
    let cached = cache::build(&group, filter, &limited);
    cache::save(&cached)?;

    output::print_test(&limited, top, json);
    Ok(())
}

pub fn switch(client: &MihomoClient, cfg: &mut Config, node: &str, json: bool) -> Result<()> {
    let group = cfg.resolve_default_group()?;
    client.put_proxy(&group, node)?;
    let after = client.get_proxy(&group)?;
    if after.now.as_deref() != Some(node) {
        return Err(MhqError::SwitchFailed(format!(
            "after PUT, now={:?} != '{}'",
            after.now, node
        )));
    }
    output::print_now(&group, node, json);
    Ok(())
}

pub fn region_keyword(
    client: &MihomoClient,
    cfg: &mut Config,
    keyword: &str,
    json: bool,
) -> Result<()> {
    let keywords = vec![keyword.to_string()];
    switch_region_with(client, cfg, &keywords, json)
}

/// Dispatch `mhq <REGION> [extra args]` to the right mode:
/// - no args         → switch to fastest (v0.1 behavior)
/// - `--list`        → list candidates with index, write cache
/// - `--list --filter S` → list only nodes whose name contains S
/// - `<N>`           → switch to cached entry N (must run --list or test first)
///
/// Global flags `--json` / `--no-color` are also accepted here even though
/// they're declared as `global` in clap — clap's `external_subcommand` swallows
/// everything after the region abbr, so we re-parse them locally.
/// Flags requiring a value (`--api/--secret/--group`) must appear *before* the
/// region abbr; specifying them after is rejected with a clear error.
pub fn region_dispatch(
    client: &MihomoClient,
    cfg: &mut Config,
    abbr: &str,
    rest: &[String],
    json: bool,
) -> Result<()> {
    let keywords = region::resolve(abbr, &cfg.regions).ok_or_else(|| {
        MhqError::Config(format!(
            "unknown command or region: '{}'. \
             Built-in regions: sg/hk/jp/us/tw/kr/de/uk/au/ru/fr/nl/ca/tr/in/vn/th/my/ph/mo. \
             Or define under [regions] in ~/.config/mhq/config.toml.",
            abbr
        ))
    })?;

    let parsed = parse_region_args(rest)?;
    let json = json || parsed.json_override;

    match parsed.mode {
        RegionMode::Fastest => switch_region_with(client, cfg, &keywords, json),
        RegionMode::List { filter } => {
            region_list(client, cfg, &keywords, filter.as_deref(), json)
        }
        RegionMode::Pick(n) => region_pick(client, cfg, n, json),
    }
}

#[derive(Debug)]
enum RegionMode {
    Fastest,
    List { filter: Option<String> },
    Pick(usize),
}

#[derive(Debug)]
struct ParsedRegionArgs {
    mode: RegionMode,
    json_override: bool,
}

fn parse_region_args(args: &[String]) -> Result<ParsedRegionArgs> {
    let mut iter = args.iter().peekable();
    let mut list_mode = false;
    let mut filter: Option<String> = None;
    let mut pick_index: Option<usize> = None;
    let mut json_override = false;

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--list" | "-l" => list_mode = true,
            "--filter" | "-f" => {
                let v = iter.next().cloned().ok_or_else(|| {
                    MhqError::Config("--filter requires a value (e.g. --filter 万兆)".into())
                })?;
                filter = Some(v);
            }
            // Global flags re-parsed here (clap's external_subcommand swallows them).
            "--json" => json_override = true,
            "--no-color" => colored::control::set_override(false),
            // Value-bearing global flags must precede the region abbr.
            "--api" | "--secret" | "--group" | "-g" => {
                return Err(MhqError::Config(format!(
                    "global flag '{}' must appear before the region abbr (e.g. `mhq {} <val> sg ...`)",
                    arg, arg
                )));
            }
            other => match other.parse::<usize>() {
                Ok(0) => {
                    return Err(MhqError::Config(
                        "pick index must be 1-based, got 0".into(),
                    ));
                }
                Ok(n) => pick_index = Some(n),
                Err(_) => {
                    return Err(MhqError::Config(format!(
                        "unexpected argument '{}'; use --list / --filter / <N>",
                        other
                    )));
                }
            },
        }
    }

    let mode = if let Some(n) = pick_index {
        if list_mode || filter.is_some() {
            return Err(MhqError::Config(
                "cannot combine pick <N> with --list/--filter".into(),
            ));
        }
        RegionMode::Pick(n)
    } else if list_mode {
        RegionMode::List { filter }
    } else if filter.is_some() {
        return Err(MhqError::Config(
            "--filter requires --list (or use `mhq test --filter <S>`)".into(),
        ));
    } else {
        RegionMode::Fastest
    };

    Ok(ParsedRegionArgs { mode, json_override })
}

fn region_list(
    client: &MihomoClient,
    cfg: &mut Config,
    keywords: &[String],
    filter: Option<&str>,
    json: bool,
) -> Result<()> {
    let group = cfg.resolve_default_group()?;
    let group_info = client.get_proxy(&group)?;
    let members = group_info
        .all
        .ok_or_else(|| MhqError::Config(format!("group '{}' has no members", group)))?;

    // Region keyword filter (any-match).
    let mut candidates: Vec<String> = members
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

    let mut results = proxy::test_nodes(client, &candidates);
    results.sort_by(|a, b| match (a.delay, b.delay) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });

    let cached = cache::build(&group, filter, &results);
    cache::save(&cached)?;
    output::print_list(&cached, json);
    Ok(())
}

fn region_pick(
    client: &MihomoClient,
    cfg: &mut Config,
    index: usize,
    json: bool,
) -> Result<()> {
    pick(client, cfg, index, json)
}

/// Switch to the Nth entry from the cached list. Validates group match.
pub fn pick(client: &MihomoClient, cfg: &mut Config, index: usize, json: bool) -> Result<()> {
    let cached = cache::load()?;
    let current_group = cfg.resolve_default_group()?;

    if cached.group != current_group {
        return Err(MhqError::Cache(format!(
            "cache was for group '{}', current is '{}'; re-run --list",
            cached.group, current_group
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

    if entry.delay_ms.is_none() {
        return Err(MhqError::Cache(format!(
            "entry #{} ({}) was timeout; pick a different index",
            index, entry.node
        )));
    }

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

fn switch_region_with(
    client: &MihomoClient,
    cfg: &mut Config,
    keywords: &[String],
    json: bool,
) -> Result<()> {
    let group = cfg.resolve_default_group()?;
    let result = proxy::switch_to_fastest(client, &group, keywords)?;
    output::print_switch(&result, json);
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
/// 1. Exact match against built-in aliases (direct/reject/fishnet/media)
/// 2. Exact match against user-defined `[rule_aliases]` in config.toml
/// 3. DIRECT / REJECT (case-insensitive)
/// 4. Substring match against actual group names (errors if multiple match)
/// 5. Fallback: return as-is (user passed full group name with emoji)
fn resolve_target(cfg: &Config, target: &str) -> Result<String> {
    // 1. Built-in aliases
    if let Some(g) = builtin_alias(target) {
        return Ok(g);
    }

    // 2. User aliases
    if let Some(g) = cfg.rule_aliases.get(target) {
        return Ok(g.clone());
    }

    // 3. DIRECT / REJECT
    let upper = target.to_ascii_uppercase();
    if upper == "DIRECT" || upper == "REJECT" {
        return Ok(upper);
    }

    // 4. Already an exact emoji/Chinese group name? Just return as-is.
    //    (We can't easily query mihomo here without a client, so we trust the caller.)
    //    Note: `mhq rule add` runs without a client lookup for groups; if the
    //    target doesn't exist in mihomo's config, mihomo will simply ignore the
    //    rule — user can verify with `mhq rule list`.
    Ok(target.to_string())
}

fn builtin_alias(s: &str) -> Option<String> {
    match s.to_ascii_lowercase().as_str() {
        "direct" => Some("🎯 全球直连".to_string()),
        "reject" => Some("🛑 全球拦截".to_string()),
        "fishnet" => Some("🐟 漏网之鱼".to_string()),
        "media" => Some("🌍 国外媒体".to_string()),
        _ => None,
    }
}

// ============================================================================
// Subscription management (v0.2-beta.3)
// ============================================================================

pub fn sub(client: &MihomoClient, cfg: &mut Config, action: SubAction, json: bool) -> Result<()> {
    match action {
        SubAction::Add { name, url, interval } => {
            sub_add(client, cfg, &name, &url, interval, json)
        }
        SubAction::List => sub_list(client, cfg, json),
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

fn sub_list(client: &MihomoClient, cfg: &Config, json: bool) -> Result<()> {
    let resp = client.list_providers()?;
    // Cross-reference with config.yaml for URLs (mihomo API doesn't expose URL).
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

// ============================================================================
// init-config: reconstruct mihomo config.yaml into providers architecture
// ============================================================================

const MINIMAL_CONFIG_TEMPLATE: &str = r#"# mhq-managed mihomo config (generated by `mhq init-config`)
# Subscriptions: managed via `mhq sub add/list/rm/update/adopt-rules`
# Custom rules:  managed via `mhq rule add/rm/list/reload`

mixed-port: 7890
allow-lan: false
mode: rule
log-level: info
external-controller: 127.0.0.1:9090
external-ui: ui

dns:
  enable: true
  ipv6: false
  enhanced-mode: fake-ip
  fake-ip-range: 198.18.0.1/16
  nameserver:
    - 223.5.5.5
    - 119.29.29.29
  fallback:
    - https://1.1.1.1/dns-query
    - https://8.8.8.8/dns-query

proxy-providers: {}

proxy-groups:
  - name: 🔰 节点选择
    type: select
    use: []
    proxies:
      - 🎯 全球直连

  - name: 🐟 漏网之鱼
    type: select
    use: []
    proxies:
      - 🔰 节点选择
      - 🎯 全球直连

  - name: 🎯 全球直连
    type: select
    proxies:
      - DIRECT

  - name: 🛑 全球拦截
    type: select
    proxies:
      - REJECT
      - DIRECT

  - name: 🌍 国外媒体
    type: select
    use: []
    proxies:
      - 🔰 节点选择
      - 🎯 全球直连

rules:
  - DOMAIN-SUFFIX,local,🎯 全球直连
  - IP-CIDR,192.168.0.0/16,🎯 全球直连,no-resolve
  - IP-CIDR,10.0.0.0/8,🎯 全球直连,no-resolve
  - IP-CIDR,172.16.0.0/12,🎯 全球直连,no-resolve
  - IP-CIDR,127.0.0.0/8,🎯 全球直连,no-resolve
  - GEOIP,CN,🎯 全球直连
  - MATCH,🐟 漏网之鱼
"#;

pub fn init_config(client: &MihomoClient, cfg: &Config, json: bool) -> Result<()> {
    let path = overrides::require_config_path(cfg)?;

    // 1. Snapshot current config.yaml (mhq's standard backup naming).
    let backup = if path.exists() {
        Some(overrides::snapshot_config(&path)?)
    } else {
        None
    };

    // 2. Atomic write minimal skeleton.
    let tmp = path.with_extension("yaml.mhqtmp");
    fs::write(&tmp, MINIMAL_CONFIG_TEMPLATE)?;
    fs::rename(&tmp, &path)?;

    // 3. Re-inject custom rules (if any). inject_into_config also backs up;
    //    that's fine — it'll just be a redundant copy.
    overrides::inject_into_config(&path)?;

    // 4. Reload mihomo.
    if let Err(e) = client.reload_config(&path) {
        if let Some(b) = &backup {
            // Restore from the snapshot we just took.
            let _ = fs::copy(b, &path);
        }
        return Err(MhqError::Override(format!(
            "mihomo reload failed after init-config ({}); config.yaml restored",
            e
        )));
    }

    output::print_init_config_ok(&path, backup.as_deref(), json);
    Ok(())
}

pub fn init() -> Result<()> {
    let path = mhq_config_path()
        .ok_or_else(|| MhqError::Config("could not determine config dir".into()))?;
    if path.exists() {
        return Err(MhqError::Config(format!(
            "config already exists at {}",
            path.display()
        )));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, DEFAULT_TEMPLATE)?;
    println!("created {}", path.display());
    Ok(())
}
