//! Upstream management — service instances, load balancing, connection pooling.

use std::sync::atomic::{AtomicUsize, Ordering};

/// A backend service instance
#[derive(Debug, Clone)]
pub struct Instance {
    pub host: String,
    pub port: u16,
    pub weight: u32,
    pub healthy: bool,
}

impl Instance {
    pub fn addr(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}

/// Load balancing strategy
#[derive(Debug, Clone, Copy, serde::Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LbStrategy {
    #[default]
    RoundRobin,
    WeightedRoundRobin,
    LeastConnections,
    ConsistentHash,
}

/// Timeout configuration for upstream connections
#[derive(Debug, Clone, serde::Deserialize)]
pub struct TimeoutConfig {
    /// Connection timeout (milliseconds)
    #[serde(default = "default_connect_timeout")]
    pub connect_ms: u64,
    /// Read timeout (milliseconds)
    #[serde(default = "default_read_timeout")]
    pub read_ms: u64,
}

impl Default for TimeoutConfig {
    fn default() -> Self {
        Self { connect_ms: 2000, read_ms: 5000 }
    }
}

fn default_connect_timeout() -> u64 { 2000 }
fn default_read_timeout() -> u64 { 5000 }

/// An upstream service with its instances and load balancing config.
pub struct Upstream {
    pub name: String,
    pub instances: Vec<Instance>,
    pub strategy: LbStrategy,
    pub timeout: TimeoutConfig,
    counter: AtomicUsize,
}

impl Upstream {
    pub fn new(name: String, instances: Vec<Instance>, strategy: LbStrategy) -> Self {
        Self { name, instances, strategy, timeout: TimeoutConfig::default(), counter: AtomicUsize::new(0) }
    }

    pub fn with_timeout(mut self, timeout: TimeoutConfig) -> Self {
        self.timeout = timeout;
        self
    }

    /// Select a healthy instance using the configured strategy.
    pub fn select(&self) -> Option<&Instance> {
        let healthy: Vec<&Instance> = self.instances.iter().filter(|i| i.healthy).collect();
        if healthy.is_empty() {
            return None;
        }

        match self.strategy {
            LbStrategy::RoundRobin => {
                let idx = self.counter.fetch_add(1, Ordering::Relaxed) % healthy.len();
                Some(healthy[idx])
            }
            LbStrategy::WeightedRoundRobin => {
                // Simplified: treat weight as repeat count
                let total_weight: u32 = healthy.iter().map(|i| i.weight).sum();
                if total_weight == 0 { return healthy.first().copied(); }
                let idx = self.counter.fetch_add(1, Ordering::Relaxed) as u32 % total_weight;
                let mut acc = 0;
                for inst in &healthy {
                    acc += inst.weight;
                    if idx < acc {
                        return Some(inst);
                    }
                }
                healthy.last().copied()
            }
            _ => {
                // Fallback to round robin for unimplemented strategies
                let idx = self.counter.fetch_add(1, Ordering::Relaxed) % healthy.len();
                Some(healthy[idx])
            }
        }
    }

    /// Mark an instance as unhealthy (passive health check)
    pub fn mark_unhealthy(&mut self, addr: &str) {
        if let Some(inst) = self.instances.iter_mut().find(|i| i.addr() == addr) {
            inst.healthy = false;
            tracing::warn!(upstream = %self.name, instance = addr, "marked unhealthy");
        }
    }

    /// Mark an instance as healthy
    pub fn mark_healthy(&mut self, addr: &str) {
        if let Some(inst) = self.instances.iter_mut().find(|i| i.addr() == addr) {
            inst.healthy = true;
            tracing::info!(upstream = %self.name, instance = addr, "marked healthy");
        }
    }
}

/// Parse "host:port" string into Instance
pub fn parse_instances(addrs: &[String]) -> Vec<Instance> {
    addrs.iter().filter_map(|addr| {
        let (host, port) = addr.rsplit_once(':')?;
        Some(Instance {
            host: host.to_string(),
            port: port.parse().ok()?,
            weight: 1,
            healthy: true,
        })
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_round_robin() {
        let upstream = Upstream::new("test".into(), vec![
            Instance { host: "a".into(), port: 80, weight: 1, healthy: true },
            Instance { host: "b".into(), port: 80, weight: 1, healthy: true },
            Instance { host: "c".into(), port: 80, weight: 1, healthy: true },
        ], LbStrategy::RoundRobin);

        assert_eq!(upstream.select().unwrap().host, "a");
        assert_eq!(upstream.select().unwrap().host, "b");
        assert_eq!(upstream.select().unwrap().host, "c");
        assert_eq!(upstream.select().unwrap().host, "a"); // wraps around
    }

    #[test]
    fn test_skip_unhealthy() {
        let upstream = Upstream::new("test".into(), vec![
            Instance { host: "a".into(), port: 80, weight: 1, healthy: false },
            Instance { host: "b".into(), port: 80, weight: 1, healthy: true },
        ], LbStrategy::RoundRobin);

        assert_eq!(upstream.select().unwrap().host, "b");
        assert_eq!(upstream.select().unwrap().host, "b"); // always b
    }

    #[test]
    fn test_all_unhealthy() {
        let upstream = Upstream::new("test".into(), vec![
            Instance { host: "a".into(), port: 80, weight: 1, healthy: false },
        ], LbStrategy::RoundRobin);

        assert!(upstream.select().is_none());
    }

    #[test]
    fn test_weighted() {
        let upstream = Upstream::new("test".into(), vec![
            Instance { host: "a".into(), port: 80, weight: 3, healthy: true },
            Instance { host: "b".into(), port: 80, weight: 1, healthy: true },
        ], LbStrategy::WeightedRoundRobin);

        let mut counts = std::collections::HashMap::new();
        for _ in 0..400 {
            let host = upstream.select().unwrap().host.clone();
            *counts.entry(host).or_insert(0) += 1;
        }
        // a should get ~75%, b ~25%
        assert!(counts["a"] > counts["b"] * 2);
    }

    #[test]
    fn test_parse_instances() {
        let addrs = vec!["10.0.0.1:8080".into(), "10.0.0.2:9090".into()];
        let instances = parse_instances(&addrs);
        assert_eq!(instances.len(), 2);
        assert_eq!(instances[0].addr(), "10.0.0.1:8080");
        assert_eq!(instances[1].port, 9090);
    }
}
