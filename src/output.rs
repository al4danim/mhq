use crate::api::{ProvidersResponse, RulesResponse};
use crate::cache::{CachedEntry, CachedList, format_age};
use crate::config::Config;
use crate::error::MhqError;
use crate::overrides::CustomRule;
use crate::subscription::mask_url;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;


#[derive(Serialize)]
struct NowJson<'a> {
    group: &'a str,
    node: &'a str,
}

pub fn print_now(group: &str, node: &str, json: bool) {
    if json {
        println!("{}", serde_json::to_string(&NowJson { group, node }).unwrap());
    } else {
        println!("{}: {}", group, node);
    }
}

#[derive(Serialize)]
struct IpJson<'a> {
    ip: &'a str,
}

pub fn print_ip(ip: &str, json: bool) {
    if json {
        println!("{}", serde_json::to_string(&IpJson { ip }).unwrap());
    } else {
        println!("{}", ip);
    }
}

fn format_delay_cell(d: Option<u32>) -> String {
    match d {
        Some(d) => format!("{:>5}ms", d),
        None => "    ---".to_string(),
    }
}

pub fn print_list(cached: &CachedList, json: bool) {
    if json {
        println!("{}", serde_json::to_string(cached).unwrap());
        return;
    }

    let header_filter = match &cached.filter {
        Some(f) => format!(" filter={}", f),
        None => String::new(),
    };
    eprintln!(
        "{}: {} ({} entries{})",
        "group",
        cached.group,
        cached.results.len(),
        header_filter
    );

    for entry in &cached.results {
        println!(
            "  {:>3}.  {}  {}",
            entry.index,
            format_delay_cell(entry.delay_ms),
            entry.node
        );
    }
}

#[derive(Serialize)]
struct PickJson<'a> {
    group: &'a str,
    index: usize,
    node: &'a str,
    delay_ms: Option<u32>,
    age: String,
}

pub fn print_pick(cached: &CachedList, entry: &CachedEntry, json: bool) {
    let age = format_age(cached.timestamp);
    if json {
        println!(
            "{}",
            serde_json::to_string(&PickJson {
                group: &cached.group,
                index: entry.index,
                node: &entry.node,
                delay_ms: entry.delay_ms,
                age: age.clone(),
            })
            .unwrap()
        );
    } else {
        let delay_str = format_delay_cell(entry.delay_ms);
        eprintln!(
            "{} {} {}  ({}, from {})",
            "→",
            format!("#{}", entry.index),
            entry.node,
            delay_str,
            age
        );
    }
}

// ============================================================================
// Rule management output (v0.2)
// ============================================================================

#[derive(Serialize)]
struct RuleJson<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    payload: &'a str,
    proxy: &'a str,
}

pub fn print_rules(resp: &RulesResponse, limit: usize, target_filter: Option<&str>, json: bool) {
    let filtered: Vec<&crate::api::RuleEntry> = resp
        .rules
        .iter()
        .filter(|r| match target_filter {
            Some(t) => r.proxy.contains(t),
            None => true,
        })
        .take(limit)
        .collect();

    if json {
        let out: Vec<_> = filtered
            .iter()
            .map(|r| RuleJson {
                kind: &r.kind,
                payload: &r.payload,
                proxy: &r.proxy,
            })
            .collect();
        println!("{}", serde_json::to_string(&out).unwrap());
        return;
    }

    if filtered.is_empty() {
        eprintln!("{}", "no rules match");
        return;
    }
    eprintln!(
        "{}: {} rules{}",
        "showing",
        filtered.len(),
        target_filter
            .map(|t| format!(" (target ~ {})", t))
            .unwrap_or_default()
    );
    for r in filtered {
        println!(
            "  {:<14} {:<40}  → {}",
            r.kind,
            truncate(&r.payload, 40),
            r.proxy
        );
    }
}

fn truncate(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let truncated: String = s.chars().take(max_chars - 1).collect();
        format!("{}…", truncated)
    }
}

#[derive(Serialize)]
struct RuleChangeJson<'a> {
    action: &'a str,
    kind: &'a str,
    payload: &'a str,
    target: &'a str,
}

pub fn print_rule_added(rule: &CustomRule, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string(&RuleChangeJson {
                action: "added",
                kind: &rule.kind,
                payload: &rule.payload,
                target: &rule.target,
            })
            .unwrap()
        );
    } else {
        eprintln!(
            "{} {} {} → {}",
            "+",
            rule.kind,
            rule.payload,
            rule.target
        );
        eprintln!("  {} run `mhq rule reload` to apply", "→");
    }
}

#[derive(Serialize)]
struct RuleRmJson<'a> {
    action: &'a str,
    pattern: &'a str,
    removed: usize,
}

pub fn print_rule_removed(pattern: &str, count: usize, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string(&RuleRmJson {
                action: "removed",
                pattern,
                removed: count,
            })
            .unwrap()
        );
    } else {
        eprintln!(
            "{} removed {} rule(s) matching {}",
            "-",
            count,
            pattern
        );
        eprintln!("  {} run `mhq rule reload` to apply", "→");
    }
}

#[derive(Serialize)]
struct ReloadJson<'a> {
    action: &'a str,
    config_path: String,
}

pub fn print_rule_reload_ok(path: &Path, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string(&ReloadJson {
                action: "reloaded",
                config_path: path.display().to_string(),
            })
            .unwrap()
        );
    } else {
        eprintln!(
            "{} mihomo config reloaded ({})",
            "✓",
            path.display()
        );
    }
}

#[derive(Serialize)]
struct SnapshotJson<'a> {
    action: &'a str,
    backup_path: String,
}

pub fn print_rule_snapshot_ok(backup: &Path, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string(&SnapshotJson {
                action: "snapshot",
                backup_path: backup.display().to_string(),
            })
            .unwrap()
        );
    } else {
        eprintln!(
            "{} backed up to {}",
            "✓",
            backup.display()
        );
    }
}

// ============================================================================
// Subscription output (v0.2-beta.3)
// ============================================================================

#[derive(Serialize)]
struct SubAddedJson<'a> {
    action: &'a str,
    name: &'a str,
    url: String,
    interval: u64,
}

pub fn print_sub_added(name: &str, url: &str, interval: u64, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string(&SubAddedJson {
                action: "added",
                name,
                url: mask_url(url),
                interval,
            })
            .unwrap()
        );
    } else {
        eprintln!(
            "{} provider {} added ({}, refresh every {}s)",
            "+",
            name,
            mask_url(url),
            interval,
        );
    }
}

pub fn print_sub_removed(name: &str, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string(&serde_json::json!({
                "action": "removed",
                "name": name,
            }))
            .unwrap()
        );
    } else {
        eprintln!("{} provider {} removed", "-", name);
    }
}

pub fn print_sub_updated(names: &[String], json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string(&serde_json::json!({
                "action": "updated",
                "providers": names,
            }))
            .unwrap()
        );
    } else if names.is_empty() {
        eprintln!("{}", "no HTTP providers to refresh");
    } else {
        eprintln!(
            "{} refreshed {} provider(s): {}",
            "↻",
            names.len(),
            names.join(", ")
        );
    }
}

pub fn print_sub_adopted(name: &str, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string(&serde_json::json!({
                "action": "adopted-rules",
                "name": name,
            }))
            .unwrap()
        );
    } else {
        eprintln!(
            "{} adopted rules from provider {}",
            "✓",
            name
        );
    }
}

#[derive(Serialize)]
struct SubItemJson<'a> {
    name: &'a str,
    vehicle_type: &'a str,
    url: Option<String>,
    nodes: usize,
    updated_at: Option<&'a str>,
    total_bytes: u64,
    expire_unix: u64,
}

pub fn print_sub_list(
    resp: &ProvidersResponse,
    urls: &HashMap<String, String>,
    json: bool,
) {
    let mut items: Vec<&crate::api::ProviderInfo> = resp.providers.values().collect();
    items.sort_by(|a, b| a.name.cmp(&b.name));

    if json {
        let out: Vec<_> = items
            .iter()
            .map(|p| SubItemJson {
                name: &p.name,
                vehicle_type: &p.vehicle_type,
                url: urls.get(&p.name).map(|u| mask_url(u)),
                nodes: p.proxies.len(),
                updated_at: p.updated_at.as_deref(),
                total_bytes: p.subscription_info.as_ref().map(|s| s.total).unwrap_or(0),
                expire_unix: p.subscription_info.as_ref().map(|s| s.expire).unwrap_or(0),
            })
            .collect();
        println!("{}", serde_json::to_string(&out).unwrap());
        return;
    }

    if items.is_empty() {
        eprintln!("{}", "no providers configured");
        return;
    }

    eprintln!(
        "  {:<14} {:<8} {:>5}  {:<24}  {}",
        "name",
        "type",
        "nodes",
        "updated",
        "url"
    );
    for p in items {
        let updated = p.updated_at.as_deref().unwrap_or("-");
        let url_short = urls
            .get(&p.name)
            .map(|u| mask_url(u))
            .unwrap_or_else(|| "(inline)".to_string());
        let updated_disp = if updated.len() > 24 {
            updated[..24].to_string()
        } else {
            updated.to_string()
        };
        println!(
            "  {:<14} {:<8} {:>5}  {:<24}  {}",
            p.name,
            p.vehicle_type,
            p.proxies.len(),
            updated_disp,
            url_short
        );
    }
}

pub fn print_sub_status(cfg: &Config, providers: Option<&ProvidersResponse>, json: bool) {
    let provider_count = providers
        .map(|r| r.providers.values().filter(|p| p.vehicle_type == "HTTP").count())
        .unwrap_or(0);
    let total_providers = providers.map(|r| r.providers.len()).unwrap_or(0);

    if json {
        println!(
            "{}",
            serde_json::to_string(&serde_json::json!({
                "providers_total": total_providers,
                "providers_http": provider_count,
                "last_adopted": cfg.subscription.last_adopted,
                "last_update": cfg.subscription.last_update,
                "user_agent": cfg.subscription.user_agent,
            }))
            .unwrap()
        );
    } else {
        println!("{}: {}", "providers", total_providers);
        println!("{}: {}", "  HTTP-pulled", provider_count);
        if let Some(name) = &cfg.subscription.last_adopted {
            println!("{}: {}", "rules adopted from", name);
        } else {
            println!("{}: {}", "rules adopted from", "(none)");
        }
        if let Some(t) = &cfg.subscription.last_update {
            println!("{}: {}", "last update", t);
        }
    }
}

pub fn print_error(err: &MhqError) {
    eprintln!("{}: {}", "error", err);
}
