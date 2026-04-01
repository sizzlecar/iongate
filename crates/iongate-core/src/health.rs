//! Health check — active and passive health checking for upstream instances.

use serde::Deserialize;

/// Health check configuration
#[derive(Debug, Clone, Deserialize)]
pub struct HealthCheckConfig {
    /// Check interval in seconds
    #[serde(default = "default_interval")]
    pub interval_secs: u64,
    /// Request timeout in seconds
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
    /// Health check path (HTTP GET)
    #[serde(default = "default_path")]
    pub path: String,
    /// Number of consecutive failures before marking unhealthy
    #[serde(default = "default_threshold")]
    pub unhealthy_threshold: u32,
    /// Number of consecutive successes before marking healthy
    #[serde(default = "default_threshold")]
    pub healthy_threshold: u32,
}

impl Default for HealthCheckConfig {
    fn default() -> Self {
        Self {
            interval_secs: 10,
            timeout_secs: 3,
            path: "/health".into(),
            unhealthy_threshold: 3,
            healthy_threshold: 2,
        }
    }
}

fn default_interval() -> u64 { 10 }
fn default_timeout() -> u64 { 3 }
fn default_path() -> String { "/health".into() }
fn default_threshold() -> u32 { 3 }

/// Passive health check result from a proxy request
#[derive(Debug)]
pub enum ProxyResult {
    Success { latency_ms: u64 },
    Failure { error: String },
    Timeout,
}

/// Evaluate if an instance should be marked unhealthy based on passive checks.
/// Returns true if the failure count exceeds the threshold.
pub fn should_mark_unhealthy(consecutive_failures: u32, threshold: u32) -> bool {
    consecutive_failures >= threshold
}

pub fn should_mark_healthy(consecutive_successes: u32, threshold: u32) -> bool {
    consecutive_successes >= threshold
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_thresholds() {
        assert!(!should_mark_unhealthy(2, 3));
        assert!(should_mark_unhealthy(3, 3));
        assert!(should_mark_healthy(2, 2));
        assert!(!should_mark_healthy(1, 2));
    }

    #[test]
    fn test_default_config() {
        let config = HealthCheckConfig::default();
        assert_eq!(config.interval_secs, 10);
        assert_eq!(config.path, "/health");
    }
}
