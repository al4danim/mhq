use crate::api::MihomoClient;
use rayon::prelude::*;

const DEFAULT_TEST_URL: &str = "http://www.gstatic.com/generate_204";
const DEFAULT_TIMEOUT_MS: u32 = 3000;

#[derive(Debug, Clone)]
pub struct DelayResult {
    pub node: String,
    /// `None` = timeout or unreachable.
    pub delay: Option<u32>,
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
