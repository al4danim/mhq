use crate::api::ProxiesResponse;
use crate::error::MhqError;
use crate::proxy::{DelayResult, SwitchResult};
use colored::Colorize;
use serde::Serialize;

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

pub fn print_error(err: &MhqError) {
    eprintln!("{}: {}", "error".red().bold(), err);
}
