use crate::api::MihomoClient;
use crate::error::{MhqError, Result};
use rayon::prelude::*;

const DEFAULT_TEST_URL: &str = "http://www.gstatic.com/generate_204";
const DEFAULT_TIMEOUT_MS: u32 = 3000;

#[derive(Debug, Clone)]
pub struct DelayResult {
    pub node: String,
    /// `None` = timeout or unreachable.
    pub delay: Option<u32>,
}

#[derive(Debug)]
pub struct SwitchResult {
    pub group: String,
    pub node: String,
    pub delay_ms: u32,
}

/// Test latency for each node concurrently via rayon.
/// Returns results in input order (rayon `par_iter().collect()` preserves order).
pub fn test_nodes(client: &MihomoClient, nodes: &[String]) -> Vec<DelayResult> {
    nodes
        .par_iter()
        .map(|name| {
            let delay = client
                .get_proxy_delay(name, DEFAULT_TEST_URL, DEFAULT_TIMEOUT_MS)
                .ok();
            DelayResult {
                node: name.clone(),
                delay,
            }
        })
        .collect()
}

/// Find the fastest node in `group` matching any of `keywords`, switch to it,
/// and return the result.
pub fn switch_to_fastest(
    client: &MihomoClient,
    group: &str,
    keywords: &[String],
) -> Result<SwitchResult> {
    let group_info = client.get_proxy(group)?;
    let members = group_info
        .all
        .ok_or_else(|| MhqError::Config(format!("group '{}' has no members", group)))?;

    let candidates: Vec<String> = members
        .into_iter()
        .filter(|n| keywords.iter().any(|kw| n.contains(kw)))
        .collect();

    if candidates.is_empty() {
        return Err(MhqError::NoNodesFound(format!(
            "no nodes in group '{}' match keywords {:?}",
            group, keywords
        )));
    }

    let results = test_nodes(client, &candidates);

    let mut alive: Vec<(String, u32)> = results
        .into_iter()
        .filter_map(|r| r.delay.map(|d| (r.node, d)))
        .collect();
    alive.sort_by_key(|(_, d)| *d);

    let (node, delay) = alive.into_iter().next().ok_or_else(|| {
        MhqError::NoNodesFound(format!(
            "all matching nodes timed out for keywords {:?}",
            keywords
        ))
    })?;

    client.put_proxy(group, &node)?;

    // Verify
    let after = client.get_proxy(group)?;
    if after.now.as_deref() != Some(node.as_str()) {
        return Err(MhqError::SwitchFailed(format!(
            "after PUT, group's now='{:?}' != requested '{}'",
            after.now, node
        )));
    }

    Ok(SwitchResult {
        group: group.to_string(),
        node,
        delay_ms: delay,
    })
}

/// Test all nodes in a group, return sorted by delay (fastest first, timeouts last).
pub fn test_group(client: &MihomoClient, group: &str) -> Result<Vec<DelayResult>> {
    let info = client.get_proxy(group)?;
    let members = info
        .all
        .ok_or_else(|| MhqError::Config(format!("group '{}' has no members", group)))?;

    let mut results = test_nodes(client, &members);
    results.sort_by(|a, b| match (a.delay, b.delay) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    Ok(results)
}
