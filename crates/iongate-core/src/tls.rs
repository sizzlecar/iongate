//! TLS termination — certificate management and SNI routing.
//!
//! Supports:
//! - Single certificate (default)
//! - Multiple certificates with SNI-based selection
//! - Certificate hot-reload without restart
//! - Upstream TLS (mTLS to backend services)

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// TLS configuration for a listener
#[derive(Debug, Clone, serde::Deserialize)]
pub struct TlsConfig {
    /// Whether TLS is enabled
    #[serde(default)]
    pub enabled: bool,
    /// Default certificate
    #[serde(default)]
    pub cert: Option<CertConfig>,
    /// SNI-based certificates (domain → cert)
    #[serde(default)]
    pub sni: HashMap<String, CertConfig>,
    /// Minimum TLS version ("1.2" or "1.3")
    #[serde(default = "default_min_version")]
    pub min_version: String,
    /// HTTPS listen port (defaults to 443)
    #[serde(default = "default_https_port")]
    pub listen_port: u16,
}

impl Default for TlsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            cert: None,
            sni: HashMap::new(),
            min_version: "1.2".into(),
            listen_port: 443,
        }
    }
}

fn default_min_version() -> String { "1.2".into() }
fn default_https_port() -> u16 { 443 }

/// Certificate + private key configuration
#[derive(Debug, Clone, serde::Deserialize)]
pub struct CertConfig {
    /// Path to certificate file (PEM)
    pub cert_path: String,
    /// Path to private key file (PEM)
    pub key_path: String,
}

impl CertConfig {
    pub fn new(cert_path: impl Into<String>, key_path: impl Into<String>) -> Self {
        Self {
            cert_path: cert_path.into(),
            key_path: key_path.into(),
        }
    }

    /// Validate that certificate and key files exist
    pub fn validate(&self) -> Result<(), String> {
        if !Path::new(&self.cert_path).exists() {
            return Err(format!("cert file not found: {}", self.cert_path));
        }
        if !Path::new(&self.key_path).exists() {
            return Err(format!("key file not found: {}", self.key_path));
        }
        Ok(())
    }
}

/// Select certificate based on SNI (Server Name Indication)
pub fn select_cert<'a>(
    sni_hostname: Option<&str>,
    default_cert: Option<&'a CertConfig>,
    sni_certs: &'a HashMap<String, CertConfig>,
) -> Option<&'a CertConfig> {
    // Try SNI match first
    if let Some(hostname) = sni_hostname {
        // Exact match
        if let Some(cert) = sni_certs.get(hostname) {
            return Some(cert);
        }
        // Wildcard match: *.example.com
        if let Some(dot_pos) = hostname.find('.') {
            let wildcard = format!("*{}", &hostname[dot_pos..]);
            if let Some(cert) = sni_certs.get(&wildcard) {
                return Some(cert);
            }
        }
    }
    // Fallback to default
    default_cert
}

/// Upstream TLS configuration (for connecting to backend over TLS)
#[derive(Debug, Clone, serde::Deserialize, Default)]
pub struct UpstreamTlsConfig {
    /// Whether to use TLS when connecting to upstream
    #[serde(default)]
    pub enabled: bool,
    /// Whether to verify upstream certificate
    #[serde(default = "default_true")]
    pub verify: bool,
    /// Custom CA certificate path (for self-signed upstream certs)
    #[serde(default)]
    pub ca_path: Option<String>,
    /// SNI hostname to send to upstream (defaults to upstream hostname)
    #[serde(default)]
    pub sni: Option<String>,
}

fn default_true() -> bool { true }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_tls_config() {
        let config = TlsConfig::default();
        assert!(!config.enabled);
        assert!(config.cert.is_none());
        assert_eq!(config.min_version, "1.2");
        assert_eq!(config.listen_port, 443);
    }

    #[test]
    fn test_sni_exact_match() {
        let default = CertConfig::new("/certs/default.pem", "/certs/default.key");
        let mut sni = HashMap::new();
        sni.insert("api.example.com".into(), CertConfig::new("/certs/api.pem", "/certs/api.key"));

        let cert = select_cert(Some("api.example.com"), Some(&default), &sni);
        assert_eq!(cert.unwrap().cert_path, "/certs/api.pem");
    }

    #[test]
    fn test_sni_wildcard_match() {
        let default = CertConfig::new("/certs/default.pem", "/certs/default.key");
        let mut sni = HashMap::new();
        sni.insert("*.example.com".into(), CertConfig::new("/certs/wild.pem", "/certs/wild.key"));

        let cert = select_cert(Some("api.example.com"), Some(&default), &sni);
        assert_eq!(cert.unwrap().cert_path, "/certs/wild.pem");
    }

    #[test]
    fn test_sni_fallback_to_default() {
        let default = CertConfig::new("/certs/default.pem", "/certs/default.key");
        let sni = HashMap::new();

        let cert = select_cert(Some("unknown.com"), Some(&default), &sni);
        assert_eq!(cert.unwrap().cert_path, "/certs/default.pem");
    }

    #[test]
    fn test_sni_no_hostname() {
        let default = CertConfig::new("/certs/default.pem", "/certs/default.key");
        let empty: HashMap<String, CertConfig> = HashMap::new();
        let cert = select_cert(None, Some(&default), &empty);
        assert_eq!(cert.unwrap().cert_path, "/certs/default.pem");
    }

    #[test]
    fn test_no_cert_available() {
        let empty: HashMap<String, CertConfig> = HashMap::new();
        let cert = select_cert(Some("test.com"), None, &empty);
        assert!(cert.is_none());
    }

    #[test]
    fn test_deserialize_tls_config() {
        let yaml = r#"
enabled: true
cert:
  cert_path: /etc/ssl/server.crt
  key_path: /etc/ssl/server.key
sni:
  api.example.com:
    cert_path: /etc/ssl/api.crt
    key_path: /etc/ssl/api.key
  "*.example.com":
    cert_path: /etc/ssl/wildcard.crt
    key_path: /etc/ssl/wildcard.key
min_version: "1.3"
listen_port: 8443
"#;
        let config: TlsConfig = serde_yaml::from_str(yaml).unwrap();
        assert!(config.enabled);
        assert_eq!(config.cert.as_ref().unwrap().cert_path, "/etc/ssl/server.crt");
        assert_eq!(config.sni.len(), 2);
        assert_eq!(config.min_version, "1.3");
        assert_eq!(config.listen_port, 8443);
    }
}
