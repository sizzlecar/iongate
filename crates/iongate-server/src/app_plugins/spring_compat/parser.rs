//! Parser for Spring Cloud Gateway YAML configuration.
//!
//! Converts `spring.cloud.gateway.routes` + `safety.sign` + `ignored.*` + etc.
//! into iongate's internal config structures.

use serde::Deserialize;
use std::collections::HashMap;

// ── Spring Gateway route model ──────────────────────────────────────────

#[derive(Debug, Clone, Deserialize)]
pub struct SpringGatewayConfig {
    #[serde(default)]
    pub spring: SpringRoot,
    #[serde(default)]
    pub safety: SafetyConfig,
    #[serde(default)]
    pub encrypt: EncryptConfig,
    #[serde(default)]
    pub ignored: IgnoredConfig,
    #[serde(default)]
    pub timezone: TimezoneConfig,
    #[serde(default)]
    pub cors: CorsConfig,
    #[serde(default)]
    pub ribbon: RibbonConfig,
    #[serde(default)]
    pub hystrix: HystrixConfig,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct SpringRoot {
    #[serde(default)]
    pub cloud: CloudConfig,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct CloudConfig {
    #[serde(default)]
    pub gateway: GatewayConfig,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct GatewayConfig {
    #[serde(default)]
    pub routes: Vec<SpringRoute>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpringRoute {
    pub id: String,
    /// e.g., "lb://quan-content-bff"
    pub uri: String,
    #[serde(default)]
    pub predicates: Vec<String>,
    #[serde(default)]
    pub filters: Vec<SpringFilter>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpringFilter {
    pub name: String,
    #[serde(default)]
    pub args: HashMap<String, String>,
}

// ── Safety / Sign ───────────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize, Default)]
pub struct SafetyConfig {
    #[serde(default)]
    pub sign: SignConfig,
    #[serde(default)]
    pub app: AppKeyConfig,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct SignConfig {
    #[serde(rename = "whiteList", default)]
    pub white_list: Vec<String>,
    #[serde(rename = "expireMinutes", default)]
    pub expire_minutes: i64,
    #[serde(rename = "keyPair", default)]
    pub key_pair: KeyPairConfig,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct KeyPairConfig {
    #[serde(rename = "publicKey", default)]
    pub public_key: String,
    #[serde(rename = "privateKey", default)]
    pub private_key: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct AppKeyConfig {
    #[serde(rename = "publicKey", default)]
    pub public_key: String,
    #[serde(rename = "privateKey", default)]
    pub private_key: String,
    #[serde(default)]
    pub channel: HashMap<String, ChannelKeyConfig>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ChannelKeyConfig {
    #[serde(rename = "minVersionCode", default)]
    pub min_version_code: i32,
    #[serde(rename = "defalutKeyPair", default)]
    pub default_key_pair: Option<KeyPairConfig>,
    #[serde(default)]
    pub special: Vec<SpecialKeyConfig>,
    #[serde(rename = "specialList", default)]
    pub special_list: Vec<SpecialListKeyConfig>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpecialKeyConfig {
    #[serde(rename = "versionCode")]
    pub version_code: i32,
    #[serde(rename = "publicKey")]
    pub public_key: String,
    #[serde(rename = "privateKey")]
    pub private_key: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpecialListKeyConfig {
    #[serde(rename = "minVersionCode")]
    pub min_version_code: i32,
    #[serde(rename = "publicKey")]
    pub public_key: String,
    #[serde(rename = "privateKey")]
    pub private_key: String,
}

// ── Encrypt ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize, Default)]
pub struct EncryptConfig {
    #[serde(rename = "whiteList", default)]
    pub white_list: Vec<String>,
    #[serde(default)]
    pub profile: String,
}

// ── Ignored URLs ────────────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize, Default)]
pub struct IgnoredConfig {
    #[serde(default)]
    pub version: IgnoredUrls,
    #[serde(default)]
    pub auth: IgnoredUrls,
    #[serde(default)]
    pub forcelogin: IgnoredUrls,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct IgnoredUrls {
    #[serde(default)]
    pub urls: Vec<String>,
}

// ── Timezone ────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize, Default)]
pub struct TimezoneConfig {
    #[serde(default)]
    pub gmt: HashMap<String, String>,
}

// ── CORS ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize, Default)]
pub struct CorsConfig {
    #[serde(rename = "allow-request-headers", default)]
    pub allow_request_headers: String,
    #[serde(rename = "allow-response-headers", default)]
    pub allow_response_headers: String,
}

// ── Ribbon ───────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize, Default)]
pub struct RibbonConfig {
    #[serde(rename = "ReadTimeout", default = "default_timeout")]
    pub read_timeout: u64,
    #[serde(rename = "ConnectTimeout", default = "default_connect_timeout")]
    pub connect_timeout: u64,
    #[serde(rename = "MaxAutoRetries", default)]
    pub max_auto_retries: u32,
    #[serde(rename = "MaxAutoRetriesNextServer", default)]
    pub max_auto_retries_next_server: u32,
}

fn default_timeout() -> u64 { 1000 }
fn default_connect_timeout() -> u64 { 1000 }

// ── Hystrix ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize, Default)]
pub struct HystrixConfig {
    #[serde(default)]
    pub command: HashMap<String, HystrixCommandConfig>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct HystrixCommandConfig {
    #[serde(default)]
    pub execution: Option<HystrixExecution>,
    #[serde(rename = "circuitBreaker", default)]
    pub circuit_breaker: Option<HystrixCircuitBreaker>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct HystrixExecution {
    #[serde(default)]
    pub isolation: Option<HystrixIsolation>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct HystrixIsolation {
    #[serde(default)]
    pub thread: Option<HystrixThread>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct HystrixThread {
    #[serde(rename = "timeoutInMilliseconds", default = "default_hystrix_timeout")]
    pub timeout_ms: u64,
}

fn default_hystrix_timeout() -> u64 { 2000 }

#[derive(Debug, Clone, Deserialize, Default)]
pub struct HystrixCircuitBreaker {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(rename = "requestVolumeThreshold", default)]
    pub request_volume_threshold: u32,
    #[serde(rename = "errorThresholdPercentage", default)]
    pub error_threshold_percentage: u32,
    #[serde(rename = "sleepWindowInMilliseconds", default)]
    pub sleep_window_ms: u64,
}

fn default_true() -> bool { true }

// ── Conversion helpers ──────────────────────────────────────────────────

impl SpringRoute {
    /// Extract service name from `lb://service-name`
    pub fn service_name(&self) -> Option<&str> {
        self.uri.strip_prefix("lb://")
    }

    /// Parse Spring Path predicates into raw path patterns (preserving wildcards).
    /// Input: `"Path=/quan/app/content/**,/quan/app/news/topic/*/feed"`
    /// Output: `["/quan/app/content/**", "/quan/app/news/topic/*/feed"]`
    pub fn path_patterns(&self) -> Vec<String> {
        self.predicates.iter()
            .filter(|p| p.starts_with("Path="))
            .flat_map(|p| {
                p.strip_prefix("Path=")
                    .unwrap_or("")
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// Get auth type from Authenticate filter
    pub fn auth_type(&self) -> Option<&str> {
        self.filters.iter()
            .find(|f| f.name == "Authenticate")
            .and_then(|f| f.args.get("type"))
            .map(|s| s.as_str())
    }
}

/// Parse the full Spring Gateway config from YAML
pub fn parse(yaml: &str) -> Result<SpringGatewayConfig, String> {
    serde_yaml::from_str(yaml).map_err(|e| format!("parse error: {}", e))
}

/// Extract unique service names from all routes
pub fn extract_service_names(config: &SpringGatewayConfig) -> Vec<String> {
    let mut services: Vec<String> = config.spring.cloud.gateway.routes.iter()
        .filter_map(|r| r.service_name())
        .map(|s| s.to_string())
        .collect();
    services.sort();
    services.dedup();
    services
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_YAML: &str = r#"
spring:
  cloud:
    gateway:
      routes:
        - id: app-quan-content-bff
          uri: lb://quan-content-bff
          predicates:
            - Path=/quan/app/content/**,/quan/loklok/content/**
          filters:
            - name: Authenticate
              args:
                type: no_auth
        - id: app-quan-user-bff-auth
          uri: lb://quan-user-bff
          predicates:
            - Path=/quan/app/user/**
          filters:
            - name: Authenticate
              args:
                type: must_auth

safety:
  sign:
    whiteList: ["/api/health", "/api/login"]
    expireMinutes: 15150000
    keyPair:
      publicKey: "test-pub"
      privateKey: "test-priv"

encrypt:
  whiteList: ["/api/health"]
  profile: test

ignored:
  version:
    urls: ["/api/health"]
  auth:
    urls: ["/api/login"]
  forcelogin:
    urls: ["/api/health", "/api/login"]

timezone:
  gmt:
    BRT: GMT-03:00
    EST: GMT-05:00
    CST: GMT-06:00

ribbon:
  ReadTimeout: 1000
  ConnectTimeout: 1000
"#;

    #[test]
    fn test_parse_routes() {
        let config = parse(TEST_YAML).unwrap();
        let routes = &config.spring.cloud.gateway.routes;
        assert_eq!(routes.len(), 2);
        assert_eq!(routes[0].id, "app-quan-content-bff");
        assert_eq!(routes[0].service_name(), Some("quan-content-bff"));
        assert_eq!(routes[1].auth_type(), Some("must_auth"));
    }

    #[test]
    fn test_path_patterns() {
        let config = parse(TEST_YAML).unwrap();
        let patterns = config.spring.cloud.gateway.routes[0].path_patterns();
        assert_eq!(patterns, vec!["/quan/app/content/**", "/quan/loklok/content/**"]);
    }

    #[test]
    fn test_sign_config() {
        let config = parse(TEST_YAML).unwrap();
        assert_eq!(config.safety.sign.white_list.len(), 2);
        assert_eq!(config.safety.sign.expire_minutes, 15150000);
        assert_eq!(config.safety.sign.key_pair.private_key, "test-priv");
    }

    #[test]
    fn test_encrypt_config() {
        let config = parse(TEST_YAML).unwrap();
        assert_eq!(config.encrypt.profile, "test");
        assert_eq!(config.encrypt.white_list.len(), 1);
    }

    #[test]
    fn test_ignored_urls() {
        let config = parse(TEST_YAML).unwrap();
        assert_eq!(config.ignored.version.urls.len(), 1);
        assert_eq!(config.ignored.auth.urls.len(), 1);
        assert_eq!(config.ignored.forcelogin.urls.len(), 2);
    }

    #[test]
    fn test_timezone() {
        let config = parse(TEST_YAML).unwrap();
        assert_eq!(config.timezone.gmt.get("EST"), Some(&"GMT-05:00".to_string()));
        assert_eq!(config.timezone.gmt.len(), 3);
    }

    #[test]
    fn test_extract_service_names() {
        let config = parse(TEST_YAML).unwrap();
        let services = extract_service_names(&config);
        assert_eq!(services, vec!["quan-content-bff", "quan-user-bff"]);
    }

    #[test]
    fn test_ribbon() {
        let config = parse(TEST_YAML).unwrap();
        assert_eq!(config.ribbon.read_timeout, 1000);
        assert_eq!(config.ribbon.connect_timeout, 1000);
    }

    #[test]
    fn test_parse_real_config() {
        // Test with the actual production config
        let real_yaml = include_str!("../../../test_fixtures/app_gateway_config.yaml");
        let config = parse(real_yaml);
        assert!(config.is_ok(), "Failed to parse real config: {:?}", config.err());
        let config = config.unwrap();
        assert!(config.spring.cloud.gateway.routes.len() > 10);
        assert!(!config.safety.sign.white_list.is_empty());
        assert!(!config.timezone.gmt.is_empty());
    }
}
