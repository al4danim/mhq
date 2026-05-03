use crate::api::MihomoClient;
use crate::config::{Config, DEFAULT_TEMPLATE, mhq_config_path};
use crate::error::{MhqError, Result};
use crate::{output, proxy, region};
use std::fs;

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

pub fn test(client: &MihomoClient, cfg: &mut Config, top: usize, json: bool) -> Result<()> {
    let group = cfg.resolve_default_group()?;
    let results = proxy::test_group(client, &group)?;
    output::print_test(&results, top, json);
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

pub fn region_abbr(
    client: &MihomoClient,
    cfg: &mut Config,
    abbr: &str,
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
    switch_region_with(client, cfg, &keywords, json)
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
