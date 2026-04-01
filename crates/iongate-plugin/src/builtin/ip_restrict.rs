//! IP restriction plugin — whitelist/blacklist based access control.
//!
//! Phase: Access (on_access)
//!
//! Config:
//! ```yaml
//! config:
//!   whitelist: ["10.0.0.0/8", "192.168.1.0/24"]
//!   blacklist: ["1.2.3.4"]
//!   ip_header: "X-Forwarded-For"
//! ```

use async_trait::async_trait;
use std::net::IpAddr;

use crate::context::RequestContext;
use crate::plugin::{Action, Plugin};
use iongate_core::error::GatewayError;

pub struct IpRestrictPlugin {
    pub whitelist: Vec<String>,
    pub blacklist: Vec<String>,
    pub ip_header: String,
}

impl Default for IpRestrictPlugin {
    fn default() -> Self {
        Self {
            whitelist: vec![],
            blacklist: vec![],
            ip_header: "x-forwarded-for".into(),
        }
    }
}

#[async_trait]
impl Plugin for IpRestrictPlugin {
    fn name(&self) -> &'static str { "ip_restrict" }

    async fn on_access(&self, ctx: &mut RequestContext) -> Result<Action, GatewayError> {
        let client_ip = ctx.request_headers
            .get(&self.ip_header)
            .and_then(|xff| xff.split(',').next())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        if client_ip.is_empty() {
            return Ok(Action::Continue);
        }

        // Blacklist check (reject if matched)
        if !self.blacklist.is_empty() && self.ip_matches(&client_ip, &self.blacklist) {
            return Err(GatewayError::forbidden("-1", format!("IP {} is blocked", client_ip)));
        }

        // Whitelist check (reject if NOT matched, only when whitelist is configured)
        if !self.whitelist.is_empty() && !self.ip_matches(&client_ip, &self.whitelist) {
            return Err(GatewayError::forbidden("-1", format!("IP {} is not allowed", client_ip)));
        }

        Ok(Action::Continue)
    }
}

impl IpRestrictPlugin {
    fn ip_matches(&self, client_ip: &str, list: &[String]) -> bool {
        let ip: IpAddr = match client_ip.parse() {
            Ok(ip) => ip,
            Err(_) => return false,
        };

        for entry in list {
            // CIDR match (simplified: exact match or prefix match)
            if entry.contains('/') {
                if cidr_contains(entry, &ip) {
                    return true;
                }
            } else if entry == client_ip {
                return true;
            }
        }
        false
    }
}

/// Simple CIDR check (supports /8, /16, /24, /32 for IPv4)
fn cidr_contains(cidr: &str, ip: &IpAddr) -> bool {
    let parts: Vec<&str> = cidr.split('/').collect();
    if parts.len() != 2 {
        return false;
    }
    let network: IpAddr = match parts[0].parse() {
        Ok(ip) => ip,
        Err(_) => return false,
    };
    let prefix_len: u32 = match parts[1].parse() {
        Ok(len) => len,
        Err(_) => return false,
    };

    match (network, ip) {
        (IpAddr::V4(net), IpAddr::V4(addr)) => {
            let net_bits = u32::from(net);
            let addr_bits = u32::from(*addr);
            let mask = if prefix_len == 0 { 0 } else { !0u32 << (32 - prefix_len) };
            (net_bits & mask) == (addr_bits & mask)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_blacklist_blocks() {
        let plugin = IpRestrictPlugin {
            blacklist: vec!["1.2.3.4".into()],
            ..Default::default()
        };
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        ctx.request_headers.insert("x-forwarded-for".into(), "1.2.3.4".into());

        assert!(plugin.on_access(&mut ctx).await.is_err());
    }

    #[tokio::test]
    async fn test_blacklist_allows() {
        let plugin = IpRestrictPlugin {
            blacklist: vec!["1.2.3.4".into()],
            ..Default::default()
        };
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        ctx.request_headers.insert("x-forwarded-for".into(), "5.6.7.8".into());

        assert!(plugin.on_access(&mut ctx).await.is_ok());
    }

    #[tokio::test]
    async fn test_whitelist_allows() {
        let plugin = IpRestrictPlugin {
            whitelist: vec!["10.0.0.0/8".into()],
            ..Default::default()
        };
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        ctx.request_headers.insert("x-forwarded-for".into(), "10.1.2.3".into());

        assert!(plugin.on_access(&mut ctx).await.is_ok());
    }

    #[tokio::test]
    async fn test_whitelist_rejects() {
        let plugin = IpRestrictPlugin {
            whitelist: vec!["10.0.0.0/8".into()],
            ..Default::default()
        };
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        ctx.request_headers.insert("x-forwarded-for".into(), "8.8.8.8".into());

        assert!(plugin.on_access(&mut ctx).await.is_err());
    }

    #[tokio::test]
    async fn test_no_ip_passthrough() {
        let plugin = IpRestrictPlugin {
            blacklist: vec!["1.2.3.4".into()],
            ..Default::default()
        };
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        assert!(plugin.on_access(&mut ctx).await.is_ok());
    }

    #[test]
    fn test_cidr_match() {
        let ip: IpAddr = "192.168.1.100".parse().unwrap();
        assert!(cidr_contains("192.168.1.0/24", &ip));
        assert!(!cidr_contains("192.168.2.0/24", &ip));
        assert!(cidr_contains("192.168.0.0/16", &ip));
        assert!(cidr_contains("0.0.0.0/0", &ip)); // match all
    }
}
