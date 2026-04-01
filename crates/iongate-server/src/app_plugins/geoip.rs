//! GeoIpPlugin — resolves country ISO code from client IP. Java order: MIN_VALUE

use async_trait::async_trait;
use maxminddb::{geoip2, Reader};
use std::net::IpAddr;
use std::sync::Arc;

use iongate_core::error::GatewayError;
use iongate_plugin::context::RequestContext;
use iongate_plugin::plugin::{Action, Plugin};

pub struct GeoIpPlugin {
    pub reader: Option<Arc<Reader<Vec<u8>>>>,
}

#[async_trait]
impl Plugin for GeoIpPlugin {
    fn name(&self) -> &'static str { "geoip" }

    async fn on_access(&self, ctx: &mut RequestContext) -> Result<Action, GatewayError> {
        let reader = match &self.reader {
            Some(r) => r,
            None => return Ok(Action::Continue),
        };

        let client_ip = ctx.request_headers
            .get("x-forwarded-for")
            .and_then(|xff| xff.split(',').next())
            .or_else(|| ctx.request_headers.get("x-real-ip").map(|s| s.as_str()))
            .map(|s| s.trim())
            .unwrap_or("127.0.0.1");

        if let Ok(ip) = client_ip.parse::<IpAddr>() {
            if let Ok(result) = reader.lookup::<geoip2::Country>(ip) {
                if let Some(code) = result.country.and_then(|c| c.iso_code) {
                    ctx.request_headers.insert("countryIsoCode".into(), code.to_string());
                    ctx.response_headers.insert("countryIsoCode".into(), code.to_string());
                }
            }
        }

        Ok(Action::Continue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_no_reader() {
        let plugin = GeoIpPlugin { reader: None };
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        assert!(plugin.on_access(&mut ctx).await.is_ok());
    }

    #[tokio::test]
    async fn test_no_ip_header() {
        let plugin = GeoIpPlugin { reader: None };
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        plugin.on_access(&mut ctx).await.unwrap();
        assert!(!ctx.request_headers.contains_key("countryIsoCode"));
    }
}
