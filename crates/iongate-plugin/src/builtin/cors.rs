//! CORS plugin — handles Cross-Origin Resource Sharing headers.
//!
//! Phase: PostProxy (on_post_proxy) — adds CORS headers to response.
//! Also handles OPTIONS preflight in Access phase.
//!
//! Config example:
//! ```yaml
//! config:
//!   allow_origins: ["*"]
//!   allow_methods: ["GET", "POST", "PUT", "DELETE", "OPTIONS"]
//!   allow_headers: ["*"]
//!   max_age: 3600
//! ```

use async_trait::async_trait;
use std::collections::HashMap;

use crate::context::RequestContext;
use crate::plugin::{Action, Plugin};
use iongate_core::error::GatewayError;

pub struct CorsPlugin {
    pub allow_origins: Vec<String>,
    pub allow_methods: Vec<String>,
    pub allow_headers: Vec<String>,
    pub max_age: u32,
}

impl Default for CorsPlugin {
    fn default() -> Self {
        Self {
            allow_origins: vec!["*".into()],
            allow_methods: vec!["GET".into(), "POST".into(), "PUT".into(), "DELETE".into(), "OPTIONS".into()],
            allow_headers: vec!["*".into()],
            max_age: 3600,
        }
    }
}

#[async_trait]
impl Plugin for CorsPlugin {
    fn name(&self) -> &'static str { "cors" }

    fn configure(&self, _config: &serde_json::Value) -> Result<(), GatewayError> {
        // TODO: parse config into fields
        Ok(())
    }

    async fn on_access(&self, ctx: &mut RequestContext) -> Result<Action, GatewayError> {
        // Handle preflight OPTIONS request
        if ctx.method.eq_ignore_ascii_case("OPTIONS") {
            self.set_cors_headers(ctx);
            ctx.response_sent = true;
            return Ok(Action::Skip);
        }
        Ok(Action::Continue)
    }

    async fn on_post_proxy(
        &self,
        ctx: &mut RequestContext,
        _status: u16,
        _response_headers: &mut HashMap<String, String>,
    ) -> Result<(), GatewayError> {
        self.set_cors_headers(ctx);
        Ok(())
    }
}

impl CorsPlugin {
    fn set_cors_headers(&self, ctx: &mut RequestContext) {
        ctx.response_headers.insert(
            "access-control-allow-origin".into(),
            self.allow_origins.join(", "),
        );
        ctx.response_headers.insert(
            "access-control-allow-methods".into(),
            self.allow_methods.join(", "),
        );
        ctx.response_headers.insert(
            "access-control-allow-headers".into(),
            self.allow_headers.join(", "),
        );
        ctx.response_headers.insert(
            "access-control-max-age".into(),
            self.max_age.to_string(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_cors_headers_added() {
        let plugin = CorsPlugin::default();
        let mut ctx = RequestContext::new("/api/test".into(), "GET".into(), None);
        let mut headers = HashMap::new();
        plugin.on_post_proxy(&mut ctx, 200, &mut headers).await.unwrap();

        assert_eq!(ctx.response_headers.get("access-control-allow-origin"), Some(&"*".to_string()));
        assert!(ctx.response_headers.get("access-control-allow-methods").unwrap().contains("GET"));
    }

    #[tokio::test]
    async fn test_preflight_options() {
        let plugin = CorsPlugin::default();
        let mut ctx = RequestContext::new("/api/test".into(), "OPTIONS".into(), None);
        let result = plugin.on_access(&mut ctx).await.unwrap();

        assert!(matches!(result, Action::Skip));
        assert!(ctx.response_sent);
        assert!(ctx.response_headers.contains_key("access-control-allow-origin"));
    }

    #[tokio::test]
    async fn test_non_options_passthrough() {
        let plugin = CorsPlugin::default();
        let mut ctx = RequestContext::new("/api/test".into(), "GET".into(), None);
        let result = plugin.on_access(&mut ctx).await.unwrap();

        assert!(matches!(result, Action::Continue));
        assert!(!ctx.response_sent);
    }
}
