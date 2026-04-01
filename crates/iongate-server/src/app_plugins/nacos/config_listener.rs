//! Nacos config listener — long-polling for config changes.
//!
//! Uses Nacos Open API:
//! - GET  /nacos/v1/cs/configs          — fetch config content
//! - POST /nacos/v1/cs/configs/listener — long-poll for changes (30s timeout)
//!
//! When a config change is detected, the callback is invoked with the new YAML content.
//! The caller is responsible for parsing and hot-swapping the config.

use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tracing::{info, warn, debug};

use super::NacosConfig;

/// A Nacos config item to watch
#[derive(Debug, Clone)]
pub struct ConfigItem {
    pub data_id: String,
    pub group: String,
}

/// Nacos config listener — watches for config file changes.
pub struct NacosConfigListener {
    nacos_config: NacosConfig,
    items: Vec<ConfigItem>,
    http: reqwest::Client,
    /// Sends (data_id, new_content) when a config changes
    change_tx: watch::Sender<Option<(String, String)>>,
    change_rx: watch::Receiver<Option<(String, String)>>,
}

impl NacosConfigListener {
    pub fn new(nacos_config: NacosConfig, items: Vec<ConfigItem>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(35)) // > 30s long-poll
            .no_proxy()
            .build()
            .unwrap_or_default();

        let (tx, rx) = watch::channel(None);

        Self {
            nacos_config,
            items,
            http,
            change_tx: tx,
            change_rx: rx,
        }
    }

    /// Subscribe to config change notifications.
    pub fn subscribe(&self) -> watch::Receiver<Option<(String, String)>> {
        self.change_rx.clone()
    }

    /// Fetch a config file content from Nacos.
    pub async fn fetch_config(&self, data_id: &str, group: &str) -> Result<String, String> {
        let url = format!(
            "{}/nacos/v1/cs/configs?dataId={}&group={}&tenant={}",
            self.nacos_config.server_addr, data_id, group, self.nacos_config.namespace
        );

        let resp = self.http.get(&url).send().await
            .map_err(|e| format!("fetch config error: {}", e))?;

        if !resp.status().is_success() {
            return Err(format!("nacos returned {}", resp.status()));
        }

        resp.text().await
            .map_err(|e| format!("read body error: {}", e))
    }

    /// Start background long-polling for all config items.
    pub fn start_listening(self: Arc<Self>) {
        for item in self.items.clone() {
            let listener = Arc::clone(&self);
            tokio::spawn(async move {
                listener.poll_loop(item).await;
            });
        }
    }

    async fn poll_loop(&self, item: ConfigItem) {
        info!(data_id = %item.data_id, group = %item.group, "nacos config listener started");

        // Fetch initial content and compute MD5
        let mut last_md5 = match self.fetch_config(&item.data_id, &item.group).await {
            Ok(content) => {
                info!(data_id = %item.data_id, len = content.len(), "initial config loaded");
                let _ = self.change_tx.send(Some((item.data_id.clone(), content.clone())));
                format!("{:x}", md5::compute(content.as_bytes()))
            }
            Err(e) => {
                warn!(data_id = %item.data_id, error = %e, "initial config fetch failed");
                String::new()
            }
        };

        loop {
            match self.long_poll(&item, &last_md5).await {
                LongPollResult::Changed => {
                    // Config changed — fetch new content
                    match self.fetch_config(&item.data_id, &item.group).await {
                        Ok(content) => {
                            let new_md5 = format!("{:x}", md5::compute(content.as_bytes()));
                            if new_md5 != last_md5 {
                                info!(data_id = %item.data_id, "config changed, notifying");
                                last_md5 = new_md5;
                                let _ = self.change_tx.send(Some((item.data_id.clone(), content)));
                            }
                        }
                        Err(e) => {
                            warn!(data_id = %item.data_id, error = %e, "config re-fetch failed");
                        }
                    }
                }
                LongPollResult::NoChange => {
                    debug!(data_id = %item.data_id, "no config change");
                }
                LongPollResult::Error(e) => {
                    warn!(data_id = %item.data_id, error = %e, "long-poll error, retry in 5s");
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
        }
    }

    /// Nacos long-polling: POST /nacos/v1/cs/configs/listener
    /// Returns after 30s timeout (no change) or immediately (change detected).
    async fn long_poll(&self, item: &ConfigItem, last_md5: &str) -> LongPollResult {
        let url = format!(
            "{}/nacos/v1/cs/configs/listener",
            self.nacos_config.server_addr
        );

        // Nacos listener format: dataId\x02group\x02md5\x02tenant\x01
        let listening_configs = format!(
            "{}\x02{}\x02{}\x02{}\x01",
            item.data_id, item.group, last_md5, self.nacos_config.namespace
        );

        let resp = self.http
            .post(&url)
            .header("Long-Pulling-Timeout", "30000")
            .form(&[("Listening-Configs", &listening_configs)])
            .send()
            .await;

        match resp {
            Ok(r) => {
                let body = r.text().await.unwrap_or_default();
                if body.trim().is_empty() {
                    LongPollResult::NoChange
                } else {
                    LongPollResult::Changed
                }
            }
            Err(e) => {
                if e.is_timeout() {
                    LongPollResult::NoChange
                } else {
                    LongPollResult::Error(e.to_string())
                }
            }
        }
    }
}

enum LongPollResult {
    Changed,
    NoChange,
    Error(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_item() {
        let item = ConfigItem {
            data_id: "quan-app-gateway.yml".into(),
            group: "DEFAULT_GROUP".into(),
        };
        assert_eq!(item.data_id, "quan-app-gateway.yml");
    }

    #[test]
    fn test_listener_format() {
        // Verify the Nacos listener wire format
        let data_id = "app.yml";
        let group = "DEFAULT_GROUP";
        let md5 = "abc123";
        let tenant = "test-ns";

        let listening = format!("{}\x02{}\x02{}\x02{}\x01", data_id, group, md5, tenant);
        assert!(listening.contains("\x02"));
        assert!(listening.ends_with("\x01"));

        let parts: Vec<&str> = listening.trim_end_matches('\x01').split('\x02').collect();
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[0], "app.yml");
        assert_eq!(parts[1], "DEFAULT_GROUP");
        assert_eq!(parts[2], "abc123");
        assert_eq!(parts[3], "test-ns");
    }

    #[test]
    fn test_md5_computation() {
        let content = "spring:\n  cloud:\n    gateway:\n      routes: []\n";
        let md5_hex = format!("{:x}", md5::compute(content.as_bytes()));
        assert_eq!(md5_hex.len(), 32); // MD5 is always 32 hex chars
    }

    #[tokio::test]
    async fn test_subscribe() {
        let config = NacosConfig {
            server_addr: "http://localhost:8848".into(),
            namespace: "test".into(),
            poll_interval_secs: 10,
        };
        let listener = NacosConfigListener::new(config, vec![]);
        let _rx = listener.subscribe();
        // Just verify subscription doesn't panic
    }
}
