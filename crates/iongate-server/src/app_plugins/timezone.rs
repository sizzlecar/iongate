//! TimezonePlugin — normalizes timezone header. Java order: 8

use async_trait::async_trait;
use std::collections::HashMap;

use iongate_core::error::GatewayError;
use iongate_plugin::context::RequestContext;
use iongate_plugin::plugin::{Action, Plugin};

const DEFAULT_TIMEZONE: &str = "GMT-05:00";

pub struct TimezonePlugin {
    pub gmt_map: HashMap<String, String>,
}

impl Default for TimezonePlugin {
    fn default() -> Self {
        Self { gmt_map: HashMap::new() }
    }
}

#[async_trait]
impl Plugin for TimezonePlugin {
    fn name(&self) -> &'static str { "timezone" }

    async fn on_pre_route(&self, ctx: &mut RequestContext) -> Result<Action, GatewayError> {
        let tz = ctx.request_headers.get("timezone").cloned().unwrap_or_default();
        let normalized = if tz.is_empty() {
            DEFAULT_TIMEZONE.to_string()
        } else {
            self.gmt_map.get(&tz).cloned().unwrap_or(tz)
        };
        ctx.request_headers.insert("timezone".into(), normalized);
        Ok(Action::Continue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_default() {
        let plugin = TimezonePlugin::default();
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        plugin.on_pre_route(&mut ctx).await.unwrap();
        assert_eq!(ctx.request_headers.get("timezone"), Some(&"GMT-05:00".to_string()));
    }

    #[tokio::test]
    async fn test_mapping() {
        let mut gmt_map = HashMap::new();
        gmt_map.insert("EST".into(), "GMT-05:00".into());
        let plugin = TimezonePlugin { gmt_map };
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        ctx.request_headers.insert("timezone".into(), "EST".into());
        plugin.on_pre_route(&mut ctx).await.unwrap();
        assert_eq!(ctx.request_headers.get("timezone"), Some(&"GMT-05:00".to_string()));
    }

    #[tokio::test]
    async fn test_passthrough() {
        let plugin = TimezonePlugin::default();
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        ctx.request_headers.insert("timezone".into(), "GMT+08:00".into());
        plugin.on_pre_route(&mut ctx).await.unwrap();
        assert_eq!(ctx.request_headers.get("timezone"), Some(&"GMT+08:00".to_string()));
    }
}
