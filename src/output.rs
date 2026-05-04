use crate::api::{ProvidersResponse, ProxiesResponse, RulesResponse};
use crate::cache::{CachedEntry, CachedList, format_age};
use crate::config::Config;
use crate::error::MhqError;
use crate::overrides::CustomRule;
use crate::proxy::{DelayResult, SwitchResult};
use crate::subscription::mask_url;
use colored::Colorize;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;

pub fn setup(no_color: bool) {
    if no_color {
        colored::control::set_override(false);
    }
}

fn color_delay(d: u32) -> colored::ColoredString {
    let s = format!("{:>5} ms", d);
    if d < 100 {
        s.green()
    } else if d < 300 {
        s.yellow()
    } else {
        s.red()
    }
}

#[derive(Serialize)]
struct NowJson<'a> {
    group: &'a str,
    node: &'a str,
}

pub fn print_now(group: &str, node: &str, json: bool) {
    if json {
        println!("{}", serde_json::to_string(&NowJson { group, node }).unwrap());
    } else {
        println!("{}: {}", group.dimmed(), node.green().bold());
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
        println!("{}", ip.cyan().bold());
    }
}

#[derive(Serialize)]
struct GroupJson<'a> {
    name: &'a str,
    kind: &'a str,
    now: Option<&'a str>,
    members: usize,
}

pub fn print_groups(resp: &ProxiesResponse, json: bool) {
    let mut items: Vec<(&String, &str, Option<&str>, usize)> = resp
        .proxies
        .iter()
        .filter(|(_, v)| matches!(v.kind.as_str(), "Selector" | "URLTest" | "Fallback"))
        .map(|(k, v)| {
            (
                k,
                v.kind.as_str(),
                v.now.as_deref(),
                v.all.as_ref().map(|a| a.len()).unwrap_or(0),
            )
        })
        .collect();
    items.sort_by_key(|(k, _, _, _)| k.as_str().to_string());

    if json {
        let out: Vec<_> = items
            .iter()
            .map(|(name, kind, now, members)| GroupJson {
                name,
                kind,
                now: *now,
                members: *members,
            })
            .collect();
        println!("{}", serde_json::to_string(&out).unwrap());
    } else {
        for (name, kind, now, members) in items {
            let now_str = now.unwrap_or("-");
            println!(
                "[{:>9}] {} ({} members) → {}",
                kind.dimmed(),
                name.bold(),
                members,
                now_str.green()
            );
        }
    }
}

#[derive(Serialize)]
struct DelayJson<'a> {
    node: &'a str,
    delay_ms: Option<u32>,
}

pub fn print_test(results: &[DelayResult], top: usize, json: bool) {
    let limited: Vec<&DelayResult> = results.iter().take(top).collect();
    if json {
        let out: Vec<_> = limited
            .iter()
            .map(|r| DelayJson {
                node: &r.node,
                delay_ms: r.delay,
            })
            .collect();
        println!("{}", serde_json::to_string(&out).unwrap());
    } else {
        for r in limited {
            match r.delay {
                None => println!("  {}  {}", "TIMEOUT".red(), r.node.dimmed()),
                Some(d) => println!("  {}  {}", color_delay(d), r.node),
            }
        }
    }
}

#[derive(Serialize)]
struct SwitchJson<'a> {
    group: &'a str,
    node: &'a str,
    delay_ms: u32,
}

pub fn print_switch(r: &SwitchResult, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string(&SwitchJson {
                group: &r.group,
                node: &r.node,
                delay_ms: r.delay_ms
            })
            .unwrap()
        );
    } else {
        println!(
            "{} {} ({})",
            "→".cyan().bold(),
            r.node.bold(),
            color_delay(r.delay_ms)
        );
    }
}

/// Pad a delay value to a fixed-width colored cell. Width is consistent across
/// success/timeout so the table aligns visually (ANSI codes are not counted by
/// `{:>N}` so we do width inside the format string before coloring).
fn format_delay_cell(d: Option<u32>) -> colored::ColoredString {
    match d {
        Some(d) if d < 100 => format!("{:>5}ms", d).green(),
        Some(d) if d < 300 => format!("{:>5}ms", d).yellow(),
        Some(d) => format!("{:>5}ms", d).red(),
        None => "    ---".dimmed(),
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
        "group".dimmed(),
        cached.group.bold(),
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
            "→".cyan().bold(),
            format!("#{}", entry.index).dimmed(),
            entry.node.bold(),
            delay_str,
            age.dimmed()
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
        eprintln!("{}", "no rules match".dimmed());
        return;
    }
    eprintln!(
        "{}: {} rules{}",
        "showing".dimmed(),
        filtered.len(),
        target_filter
            .map(|t| format!(" (target ~ {})", t))
            .unwrap_or_default()
    );
    for r in filtered {
        println!(
            "  {:<14} {:<40}  → {}",
            r.kind.cyan(),
            truncate(&r.payload, 40),
            r.proxy.bold()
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
            "+".green().bold(),
            rule.kind.cyan(),
            rule.payload,
            rule.target.bold()
        );
        eprintln!("  {} run `mhq rule reload` to apply", "→".dimmed());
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
            "-".red().bold(),
            count,
            pattern.bold()
        );
        eprintln!("  {} run `mhq rule reload` to apply", "→".dimmed());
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
            "✓".green().bold(),
            path.display().to_string().dimmed()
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
            "✓".green().bold(),
            backup.display().to_string().dimmed()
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
            "+".green().bold(),
            name.bold(),
            mask_url(url).dimmed(),
            interval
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
        eprintln!("{} provider {} removed", "-".red().bold(), name.bold());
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
        eprintln!("{}", "no HTTP providers to refresh".dimmed());
    } else {
        eprintln!(
            "{} refreshed {} provider(s): {}",
            "↻".cyan().bold(),
            names.len(),
            names.join(", ").bold()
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
            "✓".green().bold(),
            name.bold()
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
        eprintln!("{}", "no providers configured".dimmed());
        return;
    }

    eprintln!(
        "  {:<14} {:<8} {:>5}  {:<24}  {}",
        "name".dimmed(),
        "type".dimmed(),
        "nodes".dimmed(),
        "updated".dimmed(),
        "url".dimmed()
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
            p.name.bold(),
            p.vehicle_type.cyan(),
            p.proxies.len(),
            updated_disp.dimmed(),
            url_short.dimmed()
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
        println!("{}: {}", "providers".dimmed(), total_providers.to_string().bold());
        println!("{}: {}", "  HTTP-pulled".dimmed(), provider_count);
        if let Some(name) = &cfg.subscription.last_adopted {
            println!("{}: {}", "rules adopted from".dimmed(), name.bold());
        } else {
            println!("{}: {}", "rules adopted from".dimmed(), "(none)".dimmed());
        }
        if let Some(t) = &cfg.subscription.last_update {
            println!("{}: {}", "last update".dimmed(), t);
        }
    }
}

pub fn print_init_config_ok(path: &Path, backup: Option<&Path>, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string(&serde_json::json!({
                "action": "init-config",
                "config_path": path.display().to_string(),
                "backup_path": backup.map(|p| p.display().to_string()),
            }))
            .unwrap()
        );
    } else {
        eprintln!("{} config.yaml replaced with providers skeleton", "✓".green().bold());
        if let Some(b) = backup {
            eprintln!("  {} backup at {}", "→".dimmed(), b.display().to_string().dimmed());
        }
        eprintln!("  {} run {} to add subscriptions", "→".dimmed(), "mhq sub add <name> <url>".bold());
    }
}

pub fn print_error(err: &MhqError) {
    eprintln!("{}: {}", "error".red().bold(), err);
}
