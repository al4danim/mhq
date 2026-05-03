use crate::error::{MhqError, Result};
use serde::Deserialize;
use std::collections::HashMap;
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
    #[serde(rename = "type")]
    pub kind: String,
    pub now: Option<String>,
    pub all: Option<Vec<String>>,
}

#[derive(Deserialize, Debug)]
pub struct ProxiesResponse {
    pub proxies: HashMap<String, ProxyInfo>,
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

    pub fn get_proxies(&self) -> Result<ProxiesResponse> {
        Ok(self.request("GET", "/proxies").call()?.into_json()?)
    }

    pub fn get_proxy(&self, name: &str) -> Result<ProxyInfo> {
        let path = format!("/proxies/{}", pct_encode(name));
        Ok(self.request("GET", &path).call()?.into_json()?)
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
