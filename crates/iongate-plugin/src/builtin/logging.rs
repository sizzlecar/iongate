//! Access logging plugin — structured JSON access logs.
//!
//! Phase: Log (on_log) — runs after response is sent, cannot fail.
//!
//! Emits a structured log entry with request/response metadata.

use async_trait::async_trait;
use std::time::Instant;

use crate::context::RequestContext;
use crate::plugin::Plugin;

pub struct LoggingPlugin {
    /// Whether to log request headers
    pub log_headers: bool,
}

impl Default for LoggingPlugin {
    fn default() -> Self {
        Self { log_headers: false }
    }
}

#[async_trait]
impl Plugin for LoggingPlugin {
    fn name(&self) -> &'static str { "logging" }

    async fn on_access(
        &self,
        ctx: &mut crate::context::RequestContext,
    ) -> Result<crate::plugin::Action, iongate_core::error::GatewayError> {
        // Record request start time
        ctx.set("request_start", Instant::now());
        Ok(crate::plugin::Action::Continue)
    }

    async fn on_log(&self, ctx: &RequestContext) {
        let elapsed = ctx.get::<Instant>("request_start")
            .map(|start| start.elapsed().as_millis())
            .unwrap_or(0);

        let route_id = ctx.route_id.as_deref().unwrap_or("-");
        let upstream = ctx.upstream.as_deref().unwrap_or("-");
        let consumer = ctx.get::<String>("consumer")
            .map(|s| s.as_str())
            .unwrap_or("-");

        tracing::info!(
            method = %ctx.method,
            path = %ctx.path,
            route = route_id,
            upstream = upstream,
            consumer = consumer,
            latency_ms = elapsed,
            "access_log"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_records_start_time() {
        let plugin = LoggingPlugin::default();
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);

        plugin.on_access(&mut ctx).await.unwrap();
        assert!(ctx.get::<Instant>("request_start").is_some());
    }

    #[tokio::test]
    async fn test_log_doesnt_panic() {
        let plugin = LoggingPlugin::default();
        let mut ctx = RequestContext::new("/api/user".into(), "POST".into(), None);
        ctx.route_id = Some("user-api".into());
        ctx.upstream = Some("user-svc".into());
        ctx.set("request_start", Instant::now());

        // Should not panic even with partial context
        plugin.on_log(&ctx).await;
    }

    #[tokio::test]
    async fn test_log_with_empty_context() {
        let plugin = LoggingPlugin::default();
        let ctx = RequestContext::new("/".into(), "GET".into(), None);
        // Should not panic with no start time or route
        plugin.on_log(&ctx).await;
    }
}
