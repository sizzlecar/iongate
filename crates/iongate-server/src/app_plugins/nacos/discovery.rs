//! Nacos-based service discovery.
//!
//! Periodically polls Nacos HTTP API for service instances.
//! Uses the Open API: GET /nacos/v1/ns/instance/list?serviceName=xxx
//!
//! Future improvement: switch to nacos-sdk Rust crate for push-based subscription.

use iongate_core::upstream::{Instance, Upstream, LbStrategy};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;
use tracing::{info, warn};

/// Nacos discovery configuration
#[derive(Debug, Clone)]
pub struct NacosConfig {
    /// Nacos server address (e.g., "http://mse-xxx.mse.aliyuncs.com:8848")
    pub server_addr: String,
    /// Nacos namespace
    pub namespace: String,
    /// Poll interval in seconds
    pub poll_interval_secs: u64,
}

/// Nacos service discovery — manages upstream instances from Nacos.
pub struct NacosDiscovery {
    config: NacosConfig,
    http: reqwest::Client,
    /// service_name -> Upstream (shared, updated by background poller)
    upstreams: Arc<RwLock<HashMap<String, Upstream>>>,
    /// Services to subscribe to
    services: Vec<String>,
}

#[derive(Deserialize)]
struct NacosInstanceListResponse {
    #[serde(default)]
    hosts: Vec<NacosInstance>,
}

#[derive(Deserialize)]
struct NacosInstance {
    ip: String,
    port: u16,
    #[serde(default = "default_weight")]
    weight: f64,
    #[serde(default = "default_healthy")]
    healthy: bool,
    #[serde(default = "default_enabled")]
    enabled: bool,
}

fn default_weight() -> f64 { 1.0 }
fn default_healthy() -> bool { true }
fn default_enabled() -> bool { true }

impl NacosDiscovery {
    pub fn new(config: NacosConfig, services: Vec<String>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .no_proxy()
            .build()
            .unwrap_or_default();

        Self {
            config,
            http,
            upstreams: Arc::new(RwLock::new(HashMap::new())),
            services,
        }
    }

    /// Get upstream for a service (lock-free read)
    pub async fn get_upstream(&self, service_name: &str) -> Option<Upstream> {
        let upstreams = self.upstreams.read().await;
        upstreams.get(service_name).map(|u| {
            // Clone instances for a new Upstream with fresh counter
            Upstream::new(u.name.clone(), u.instances.clone(), LbStrategy::RoundRobin)
        })
    }

    /// Select an instance for a service
    pub async fn select_instance(&self, service_name: &str) -> Option<String> {
        let upstreams = self.upstreams.read().await;
        upstreams.get(service_name)
            .and_then(|u| u.select())
            .map(|i| i.addr())
    }

    /// Start background polling for all registered services
    pub fn start_polling(self: &Arc<Self>) {
        let this = Arc::clone(self);
        tokio::spawn(async move {
            info!(
                services = ?this.services,
                interval = this.config.poll_interval_secs,
                "nacos discovery polling started"
            );

            // Initial fetch
            this.refresh_all().await;

            let mut interval = tokio::time::interval(
                Duration::from_secs(this.config.poll_interval_secs)
            );
            loop {
                interval.tick().await;
                this.refresh_all().await;
            }
        });
    }

    async fn refresh_all(&self) {
        for service in &self.services {
            match self.fetch_instances(service).await {
                Ok(instances) => {
                    let mut upstreams = self.upstreams.write().await;
                    let upstream = Upstream::new(
                        service.clone(),
                        instances.clone(),
                        LbStrategy::RoundRobin,
                    );
                    let count = instances.len();
                    upstreams.insert(service.clone(), upstream);
                    tracing::debug!(service = %service, instances = count, "nacos refreshed");
                }
                Err(e) => {
                    warn!(service = %service, error = %e, "nacos fetch failed");
                }
            }
        }
    }

    async fn fetch_instances(&self, service_name: &str) -> Result<Vec<Instance>, String> {
        let url = format!(
            "{}/nacos/v1/ns/instance/list?serviceName={}&namespaceId={}&healthyOnly=true",
            self.config.server_addr, service_name, self.config.namespace
        );

        let resp = self.http.get(&url).send().await
            .map_err(|e| format!("http error: {}", e))?;

        let body = resp.text().await
            .map_err(|e| format!("body read error: {}", e))?;

        let nacos_resp: NacosInstanceListResponse = serde_json::from_str(&body)
            .map_err(|e| format!("json parse error: {} (body: {})", e, &body[..body.len().min(200)]))?;

        let instances: Vec<Instance> = nacos_resp.hosts.iter()
            .filter(|h| h.healthy && h.enabled)
            .map(|h| Instance {
                host: h.ip.clone(),
                port: h.port,
                weight: h.weight as u32,
                healthy: true,
            })
            .collect();

        Ok(instances)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_nacos_config() {
        let config = NacosConfig {
            server_addr: "http://localhost:8848".into(),
            namespace: "test".into(),
            poll_interval_secs: 10,
        };
        assert_eq!(config.namespace, "test");
    }

    #[test]
    fn test_parse_nacos_response() {
        let json = r#"{"hosts":[{"ip":"10.0.0.1","port":8080,"weight":1.0,"healthy":true,"enabled":true},{"ip":"10.0.0.2","port":8080,"weight":1.0,"healthy":false,"enabled":true}]}"#;
        let resp: NacosInstanceListResponse = serde_json::from_str(json).unwrap();
        assert_eq!(resp.hosts.len(), 2);

        let healthy: Vec<_> = resp.hosts.iter().filter(|h| h.healthy && h.enabled).collect();
        assert_eq!(healthy.len(), 1);
        assert_eq!(healthy[0].ip, "10.0.0.1");
    }

    #[test]
    fn test_parse_empty_response() {
        let json = r#"{"hosts":[]}"#;
        let resp: NacosInstanceListResponse = serde_json::from_str(json).unwrap();
        assert!(resp.hosts.is_empty());
    }
}
