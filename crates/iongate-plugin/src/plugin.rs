//! Plugin trait — the 6-phase extension model.
//!
//! Every feature is a plugin. The engine knows nothing about what plugins do.
//! Plugins communicate through RequestContext, not direct dependency.

use async_trait::async_trait;
use std::collections::HashMap;

use crate::context::RequestContext;
use iongate_core::error::GatewayError;

/// Control flow after a plugin executes.
#[derive(Debug)]
pub enum Action {
    /// Continue to next plugin in this phase
    Continue,
    /// Skip remaining plugins in this phase
    Skip,
}

/// The 6-phase plugin trait.
///
/// All methods have default no-op implementations.
/// Plugins only override the phases they participate in.
///
/// Native Rust plugins implement this trait directly.
/// WASM plugins are wrapped by a `WasmPlugin` adapter that translates
/// WASM function calls into this trait.
#[async_trait]
pub trait Plugin: Send + Sync {
    /// Unique plugin name (for config, logging, metrics)
    fn name(&self) -> &'static str;

    /// Initialize plugin with its config section.
    /// Called once at startup and on hot-reload.
    fn configure(&self, _config: &serde_json::Value) -> Result<(), GatewayError> {
        Ok(())
    }

    /// Whether this plugin is active for the given request.
    /// Override for whitelist/blacklist logic.
    fn matches(&self, _ctx: &RequestContext) -> bool {
        true
    }

    // ───── Phase 1: Access ─────
    /// Auth, IP check, rate limit. Return Err to reject.
    async fn on_access(&self, _ctx: &mut RequestContext) -> Result<Action, GatewayError> {
        Ok(Action::Continue)
    }

    // ───── Phase 2: Pre-Route ─────
    /// Header injection, request rewrite before routing.
    async fn on_pre_route(&self, _ctx: &mut RequestContext) -> Result<Action, GatewayError> {
        Ok(Action::Continue)
    }

    // ───── Phase 3: Pre-Proxy ─────
    /// Sign verification, circuit break, cache check.
    /// Can access/modify request body.
    async fn on_pre_proxy(
        &self,
        _ctx: &mut RequestContext,
        _body: &mut Option<Vec<u8>>,
    ) -> Result<Action, GatewayError> {
        Ok(Action::Continue)
    }

    // ───── Phase 4: Post-Proxy ─────
    /// Inspect/modify response headers from upstream.
    async fn on_post_proxy(
        &self,
        _ctx: &mut RequestContext,
        _status: u16,
        _response_headers: &mut HashMap<String, String>,
    ) -> Result<(), GatewayError> {
        Ok(())
    }

    // ───── Phase 5: Response ─────
    /// Transform response body (i18n, encryption, etc.)
    async fn on_response(
        &self,
        _ctx: &mut RequestContext,
        body: Vec<u8>,
    ) -> Result<Vec<u8>, GatewayError> {
        Ok(body)
    }

    // ───── Phase 5b: Stream ─────
    /// Process response chunks one by one (SSE, gRPC streaming, chunked transfer).
    /// Only called when the response is streaming (ctx.streaming == true).
    ///
    /// Return values:
    /// - `Ok(Some(data))` — modified chunk, send to client
    /// - `Ok(None)` — swallow this chunk, don't send
    /// - `Err(...)` — abort the stream, send error to client
    async fn on_response_chunk(
        &self,
        _ctx: &mut RequestContext,
        chunk: &[u8],
        _is_last: bool,
    ) -> Result<Option<Vec<u8>>, GatewayError> {
        Ok(Some(chunk.to_vec()))
    }

    // ───── Phase 6: Log ─────
    /// Access logging, metrics emission. Cannot modify request/response.
    async fn on_log(&self, _ctx: &RequestContext) {
        // no-op
    }
}

/// Plugin instance with its priority and scope.
pub struct PluginInstance {
    pub plugin: Box<dyn Plugin>,
    /// Execution order within a phase (lower = earlier)
    pub priority: i32,
    /// Whether this is a global plugin or route-level plugin
    pub scope: PluginScope,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PluginScope {
    /// Runs on every request
    Global,
    /// Runs only on routes that reference this plugin
    Route,
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestPlugin;

    #[async_trait]
    impl Plugin for TestPlugin {
        fn name(&self) -> &'static str { "test" }
    }

    #[tokio::test]
    async fn test_default_implementations() {
        let p = TestPlugin;
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);

        assert!(p.matches(&ctx));
        assert!(p.on_access(&mut ctx).await.is_ok());
        assert!(p.on_pre_route(&mut ctx).await.is_ok());

        let mut body = None;
        assert!(p.on_pre_proxy(&mut ctx, &mut body).await.is_ok());

        let result = p.on_response(&mut ctx, b"data".to_vec()).await.unwrap();
        assert_eq!(result, b"data"); // passthrough

        p.on_log(&ctx).await; // no panic
    }
}
