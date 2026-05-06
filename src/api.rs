use crate::error::{MhqError, Result};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

pub struct MihomoClient {
    api: String,
    secret: Option<String>,
    agent: ureq::Agent,
    proxy_port: OnceLock<u16>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct ProxyInfo {
    pub now: Option<String>,
    pub all: Option<Vec<String>>,
    // Deserialized for completeness; group detection uses `all` instead of
    // enumerating type strings, so this field is currently unused.
    #[allow(dead_code)]
    #[serde(rename = "type", default)]
    pub kind: String,
}

#[derive(Deserialize, Debug)]
struct ProxiesResponse {
    proxies: HashMap<String, ProxyInfo>,
}

#[derive(Deserialize, Debug)]
struct DelayResponse {
    delay: Option<u32>,
    message: Option<String>,
}

#[derive(Deserialize, Debug)]
struct MihomoConfigsResponse {
    #[serde(rename = "mixed-port")]
    mixed_port: Option<u16>,
    port: Option<u16>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct RuleEntry {
    #[serde(rename = "type")]
    pub kind: String,
    pub payload: String,
    pub proxy: String,
}

#[derive(Deserialize, Debug)]
pub struct RulesResponse {
    pub rules: Vec<RuleEntry>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[allow(dead_code)] // upload/download surfaced via JSON but not in default print yet
pub struct SubscriptionInfo {
    #[serde(rename = "Total", default)]
    pub total: u64,
    #[serde(rename = "Upload", default)]
    pub upload: u64,
    #[serde(rename = "Download", default)]
    pub download: u64,
    #[serde(rename = "Expire", default)]
    pub expire: u64, // unix timestamp
}

#[derive(Deserialize, Debug, Clone)]
pub struct ProviderInfo {
    pub name: String,
    #[serde(rename = "vehicleType")]
    pub vehicle_type: String, // "HTTP" / "File" / "Compatible"
    #[serde(default)]
    pub proxies: Vec<serde_json::Value>,
    #[serde(rename = "subscriptionInfo", default)]
    pub subscription_info: Option<SubscriptionInfo>,
    #[serde(rename = "updatedAt", default)]
    pub updated_at: Option<String>,
}

#[derive(Deserialize, Debug)]
pub struct ProvidersResponse {
    pub providers: HashMap<String, ProviderInfo>,
}

impl MihomoClient {
    pub fn new(api: String, secret: Option<String>) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(10))
            .build();
        Self {
            api,
            secret,
            agent,
            proxy_port: OnceLock::new(),
        }
    }

    fn request(&self, method: &str, path: &str) -> ureq::Request {
        let url = format!("{}{}", self.api.trim_end_matches('/'), path);
        let mut req = self.agent.request(method, &url);
        if let Some(s) = &self.secret {
            req = req.set("Authorization", &format!("Bearer {}", s));
        }
        req
    }

    pub fn get_proxy(&self, name: &str) -> Result<ProxyInfo> {
        let path = format!("/proxies/{}", pct_encode(name));
        Ok(self.request("GET", &path).call()?.into_json()?)
    }

    /// Fetch the full proxy map from mihomo in one request.
    /// Returns every proxy and group keyed by name.
    pub fn list_all_proxies(&self) -> Result<HashMap<String, ProxyInfo>> {
        let resp: ProxiesResponse = self.request("GET", "/proxies").call()?.into_json()?;
        Ok(resp.proxies)
    }

    pub fn put_proxy(&self, group: &str, node: &str) -> Result<()> {
        let path = format!("/proxies/{}", pct_encode(group));
        let body = serde_json::json!({ "name": node });
        self.request("PUT", &path).send_json(body)?;
        Ok(())
    }

    /// Test latency for a single proxy. Returns the delay in ms, or an error
    /// (typically `MhqError::Network` for timeout).
    pub fn get_proxy_delay(&self, name: &str, url: &str, timeout_ms: u32) -> Result<u32> {
        let path = format!(
            "/proxies/{}/delay?url={}&timeout={}",
            pct_encode(name),
            pct_encode(url),
            timeout_ms
        );
        let resp: DelayResponse = self.request("GET", &path).call()?.into_json()?;
        match resp.delay {
            Some(d) => Ok(d),
            None => Err(MhqError::Network(
                resp.message.unwrap_or_else(|| "timeout".to_string()),
            )),
        }
    }

    /// Lazy-load mihomo's HTTP proxy port (mixed-port preferred, else port).
    pub fn proxy_port(&self) -> Result<u16> {
        if let Some(p) = self.proxy_port.get() {
            return Ok(*p);
        }
        let resp: MihomoConfigsResponse = self.request("GET", "/configs").call()?.into_json()?;
        let port = resp
            .mixed_port
            .or(resp.port)
            .ok_or_else(|| MhqError::Config("mihomo has no mixed-port or port".into()))?;
        let _ = self.proxy_port.set(port);
        Ok(port)
    }

    /// Fetch all currently active rules from mihomo.
    pub fn get_rules(&self) -> Result<RulesResponse> {
        Ok(self.request("GET", "/rules").call()?.into_json()?)
    }

    /// List all proxy-providers and their state (HTTP-pulled subscriptions
    /// have `vehicleType=HTTP` plus `subscriptionInfo` and `updatedAt`).
    pub fn list_providers(&self) -> Result<ProvidersResponse> {
        Ok(self.request("GET", "/providers/proxies").call()?.into_json()?)
    }

    /// Trigger refresh of a single proxy-provider (HTTP type). Returns immediately;
    /// mihomo fetches the URL asynchronously.
    pub fn update_provider(&self, name: &str) -> Result<()> {
        let path = format!("/providers/proxies/{}", pct_encode(name));
        self.request("PUT", &path).call()?;
        Ok(())
    }

    /// Tell mihomo to reload config from disk. `path` is the absolute path to
    /// the mihomo config.yaml. Mihomo will re-read and re-parse it.
    ///
    /// NOTE: reload is synchronous server-side — when the new config introduces
    /// HTTP proxy-providers, mihomo fetches each provider's URL before returning.
    /// This can take 30s+ on slow airports. Override the per-request timeout.
    pub fn reload_config(&self, path: &Path) -> Result<()> {
        let body = serde_json::json!({
            "path": path.to_string_lossy().to_string(),
        });
        self.request("PUT", "/configs?force=true")
            .timeout(Duration::from_secs(120))
            .send_json(body)?;
        Ok(())
    }

    /// Fetch outbound IP by sending an HTTP request through mihomo's proxy port.
    pub fn get_outbound_ip(&self) -> Result<String> {
        let port = self.proxy_port()?;
        let proxy_url = format!("http://127.0.0.1:{}", port);
        let proxy = ureq::Proxy::new(&proxy_url)
            .map_err(|e| MhqError::Network(format!("invalid proxy url: {}", e)))?;
        let agent = ureq::AgentBuilder::new()
            .proxy(proxy)
            .timeout(Duration::from_secs(10))
            .build();
        let body = agent.get("https://api.ipify.org").call()?.into_string()?;
        Ok(body.trim().to_string())
    }
}

fn pct_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}
