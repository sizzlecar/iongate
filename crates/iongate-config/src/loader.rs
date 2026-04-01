//! YAML configuration loader.
//!
//! Loads the gateway configuration from a YAML file.
//! This is the primary config source for single-node deployment.

use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;

use iongate_core::router::{RouteRule, RoutePredicate};
use iongate_core::upstream::LbStrategy;

/// Top-level gateway configuration (deserialized from YAML)
#[derive(Debug, Clone, Deserialize)]
pub struct GatewayConfig {
    /// Listen address (e.g., "0.0.0.0:8080")
    #[serde(default = "default_listen")]
    pub listen: String,

    /// Route definitions
    #[serde(default)]
    pub routes: Vec<RouteConfig>,

    /// Upstream service definitions
    #[serde(default)]
    pub upstreams: HashMap<String, UpstreamConfig>,

    /// Global plugin configuration (plugin_name -> config)
    #[serde(default)]
    pub global_plugins: Vec<PluginRef>,

    /// Plugin-specific settings (plugin_name -> arbitrary config)
    #[serde(default)]
    pub plugin_settings: HashMap<String, serde_json::Value>,

    /// Health check defaults
    #[serde(default)]
    pub health_check: iongate_core::health::HealthCheckConfig,
}

/// A route in config YAML — simplified syntax that converts to RouteRule
#[derive(Debug, Clone, Deserialize)]
pub struct RouteConfig {
    pub id: String,
    /// Path prefix (shorthand for PathPrefix predicate)
    #[serde(default)]
    pub path: Option<String>,
    /// Full predicate list (for advanced matching)
    #[serde(default)]
    pub predicates: Vec<RoutePredicate>,
    /// Target upstream name
    pub upstream: String,
    /// Route-level plugins
    #[serde(default)]
    pub plugins: Vec<PluginRef>,
    /// Route priority (higher = matched first)
    #[serde(default)]
    pub priority: i32,
    /// Arbitrary metadata (passed to plugins via RequestContext)
    #[serde(default)]
    pub metadata: HashMap<String, serde_json::Value>,
}

/// Reference to a plugin with optional inline config
#[derive(Debug, Clone, Deserialize)]
pub struct PluginRef {
    pub name: String,
    #[serde(default)]
    pub config: serde_json::Value,
}

/// Upstream definition
#[derive(Debug, Clone, Deserialize)]
pub struct UpstreamConfig {
    /// Backend addresses ["host:port", ...]
    pub nodes: Vec<String>,
    /// Load balancing strategy
    #[serde(default)]
    pub strategy: LbStrategy,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            listen: default_listen(),
            routes: vec![],
            upstreams: HashMap::new(),
            global_plugins: vec![],
            plugin_settings: HashMap::new(),
            health_check: Default::default(),
        }
    }
}

fn default_listen() -> String { "0.0.0.0:8080".into() }

impl RouteConfig {
    /// Convert to core RouteRule
    pub fn to_route_rule(&self) -> RouteRule {
        let mut predicates = self.predicates.clone();
        // If `path` shorthand is used, prepend a PathPrefix predicate
        if let Some(ref path) = self.path {
            predicates.insert(0, RoutePredicate::PathPrefix(path.clone()));
        }

        // Inject plugin names into metadata so Pipeline can look them up
        let mut metadata = self.metadata.clone();
        if !self.plugins.is_empty() {
            let plugin_names: Vec<serde_json::Value> = self.plugins
                .iter()
                .map(|p| serde_json::Value::String(p.name.clone()))
                .collect();
            metadata.insert("plugins".into(), serde_json::Value::Array(plugin_names));
        }

        RouteRule {
            id: self.id.clone(),
            predicates,
            upstream: self.upstream.clone(),
            metadata,
            priority: self.priority,
        }
    }
}

/// Load gateway config from a YAML file
pub fn load_from_file(path: impl AsRef<Path>) -> Result<GatewayConfig, ConfigError> {
    let content = std::fs::read_to_string(path.as_ref())
        .map_err(|e| ConfigError(format!("read file: {}", e)))?;
    load_from_str(&content)
}

/// Load gateway config from a YAML string
pub fn load_from_str(yaml: &str) -> Result<GatewayConfig, ConfigError> {
    serde_yaml::from_str(yaml)
        .map_err(|e| ConfigError(format!("parse yaml: {}", e)))
}

#[derive(Debug)]
pub struct ConfigError(pub String);

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ConfigError: {}", self.0)
    }
}

impl std::error::Error for ConfigError {}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_YAML: &str = r#"
listen: "0.0.0.0:9090"

upstreams:
  user-service:
    nodes: ["10.0.0.1:8080", "10.0.0.2:8080"]
    strategy: weighted_round_robin
  config-service:
    nodes: ["10.0.1.1:8080"]

global_plugins:
  - name: cors
  - name: logging
    config:
      format: json

routes:
  - id: user-api
    path: /api/user
    upstream: user-service
    priority: 10
    plugins:
      - name: auth
        config: { type: must_auth }
      - name: rate_limit
        config: { qps: 100 }
    metadata:
      service_version: "2.0"

  - id: config-api
    path: /api/config
    upstream: config-service
    plugins:
      - name: auth
        config: { type: optional }

plugin_settings:
  auth:
    jwt_secret: "my-secret"
    ignored_urls: ["/api/health", "/api/login"]
  rate_limit:
    default_qps: 50
"#;

    #[test]
    fn test_load_full_config() {
        let config = load_from_str(SAMPLE_YAML).unwrap();
        assert_eq!(config.listen, "0.0.0.0:9090");
        assert_eq!(config.routes.len(), 2);
        assert_eq!(config.upstreams.len(), 2);
        assert_eq!(config.global_plugins.len(), 2);
    }

    #[test]
    fn test_route_conversion() {
        let config = load_from_str(SAMPLE_YAML).unwrap();
        let rule = config.routes[0].to_route_rule();
        assert_eq!(rule.id, "user-api");
        assert_eq!(rule.upstream, "user-service");
        assert_eq!(rule.priority, 10);
        // path shorthand converted to predicate
        assert!(!rule.predicates.is_empty());
        // plugins injected into metadata
        let plugins = rule.metadata.get("plugins").unwrap().as_array().unwrap();
        assert_eq!(plugins.len(), 2);
        assert_eq!(plugins[0], "auth");
    }

    #[test]
    fn test_upstream_config() {
        let config = load_from_str(SAMPLE_YAML).unwrap();
        let user_svc = &config.upstreams["user-service"];
        assert_eq!(user_svc.nodes.len(), 2);
        assert!(matches!(user_svc.strategy, LbStrategy::WeightedRoundRobin));
    }

    #[test]
    fn test_plugin_settings() {
        let config = load_from_str(SAMPLE_YAML).unwrap();
        let auth = &config.plugin_settings["auth"];
        assert_eq!(auth["jwt_secret"], "my-secret");
        let ignored = auth["ignored_urls"].as_array().unwrap();
        assert_eq!(ignored.len(), 2);
    }

    #[test]
    fn test_default_config() {
        let config = load_from_str("{}").unwrap();
        assert_eq!(config.listen, "0.0.0.0:8080");
        assert!(config.routes.is_empty());
    }

    #[test]
    fn test_invalid_yaml() {
        assert!(load_from_str("invalid: [yaml: {broken").is_err());
    }
}
