//! Plugin pipeline — 6-phase orchestrator with telemetry.
//!
//! The pipeline automatically wraps each plugin call with timing metrics
//! and error tracking. Plugins don't need to instrument themselves.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use tracing::{info, warn, debug};

use crate::context::RequestContext;
use crate::plugin::{Action, Plugin, PluginInstance, PluginScope};
use iongate_core::error::GatewayError;

/// The plugin pipeline. Owns all plugin instances and runs them in order.
pub struct Pipeline {
    /// Global plugins (sorted by priority)
    global: Vec<Arc<PluginInstance>>,
    /// Route-level plugins keyed by plugin name (instantiated per-route)
    route_plugins: HashMap<String, Arc<PluginInstance>>,
}

impl Pipeline {
    pub fn new(mut plugins: Vec<PluginInstance>) -> Self {
        plugins.sort_by_key(|p| p.priority);

        let mut global = Vec::new();
        let mut route_plugins = HashMap::new();

        for p in plugins {
            let arc = Arc::new(p);
            match arc.scope {
                PluginScope::Global => global.push(arc),
                PluginScope::Route => {
                    route_plugins.insert(arc.plugin.name().to_string(), arc);
                }
            }
        }

        info!(
            global_count = global.len(),
            route_count = route_plugins.len(),
            "pipeline initialized"
        );
        Self { global, route_plugins }
    }

    /// Get active plugins for a request: global + route-specific
    fn active_plugins(&self, ctx: &RequestContext) -> Vec<&Arc<PluginInstance>> {
        let mut active: Vec<&Arc<PluginInstance>> = self.global.iter()
            .filter(|p| p.plugin.matches(ctx))
            .collect();

        // Add route-level plugins if route metadata references them
        if let Some(route_plugins) = ctx.route_metadata.get("plugins") {
            if let Some(arr) = route_plugins.as_array() {
                for item in arr {
                    if let Some(name) = item.as_str() {
                        if let Some(p) = self.route_plugins.get(name) {
                            if p.plugin.matches(ctx) {
                                active.push(p);
                            }
                        }
                    }
                }
            }
        }

        active.sort_by_key(|p| p.priority);
        active
    }

    /// Phase 1: Access
    pub async fn run_access(&self, ctx: &mut RequestContext) -> Result<(), GatewayError> {
        for p in self.active_plugins(ctx) {
            let start = Instant::now();
            match p.plugin.on_access(ctx).await {
                Ok(Action::Continue) => {
                    debug!(plugin = p.plugin.name(), phase = "access", elapsed_us = start.elapsed().as_micros() as u64);
                }
                Ok(Action::Skip) => {
                    debug!(plugin = p.plugin.name(), phase = "access", "skip");
                    break;
                }
                Err(e) => {
                    warn!(plugin = p.plugin.name(), phase = "access", error = %e, "rejected");
                    return Err(e);
                }
            }
            if ctx.response_sent { break; }
        }
        Ok(())
    }

    /// Phase 2: Pre-Route
    pub async fn run_pre_route(&self, ctx: &mut RequestContext) -> Result<(), GatewayError> {
        for p in self.active_plugins(ctx) {
            let start = Instant::now();
            match p.plugin.on_pre_route(ctx).await {
                Ok(Action::Continue) => {
                    debug!(plugin = p.plugin.name(), phase = "pre_route", elapsed_us = start.elapsed().as_micros() as u64);
                }
                Ok(Action::Skip) => break,
                Err(e) => {
                    warn!(plugin = p.plugin.name(), phase = "pre_route", error = %e, "rejected");
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    /// Phase 3: Pre-Proxy
    pub async fn run_pre_proxy(&self, ctx: &mut RequestContext, body: &mut Option<Vec<u8>>) -> Result<(), GatewayError> {
        for p in self.active_plugins(ctx) {
            let start = Instant::now();
            match p.plugin.on_pre_proxy(ctx, body).await {
                Ok(Action::Continue) => {
                    debug!(plugin = p.plugin.name(), phase = "pre_proxy", elapsed_us = start.elapsed().as_micros() as u64);
                }
                Ok(Action::Skip) => break,
                Err(e) => {
                    warn!(plugin = p.plugin.name(), phase = "pre_proxy", error = %e, "rejected");
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    /// Phase 4: Post-Proxy
    pub async fn run_post_proxy(&self, ctx: &mut RequestContext, status: u16, headers: &mut HashMap<String, String>) -> Result<(), GatewayError> {
        for p in self.active_plugins(ctx) {
            p.plugin.on_post_proxy(ctx, status, headers).await?;
        }
        Ok(())
    }

    /// Phase 5: Response (runs in reverse priority — innermost plugin first)
    pub async fn run_response(&self, ctx: &mut RequestContext, mut body: Vec<u8>) -> Result<Vec<u8>, GatewayError> {
        let plugins = self.active_plugins(ctx);
        for p in plugins.into_iter().rev() {
            let start = Instant::now();
            body = p.plugin.on_response(ctx, body).await?;
            debug!(plugin = p.plugin.name(), phase = "response", elapsed_us = start.elapsed().as_micros() as u64);
        }
        Ok(body)
    }

    /// Phase 5b: Stream — process a single response chunk through all plugins.
    /// Returns the (possibly modified) chunk, or None to swallow it.
    pub async fn run_response_chunk(
        &self,
        ctx: &mut RequestContext,
        chunk: &[u8],
        is_last: bool,
    ) -> Result<Option<Vec<u8>>, GatewayError> {
        let mut current: Option<Vec<u8>> = Some(chunk.to_vec());

        for p in self.active_plugins(ctx) {
            if let Some(data) = current {
                current = p.plugin.on_response_chunk(ctx, &data, is_last).await?;
            } else {
                break; // chunk was swallowed
            }
        }

        // Update streaming stats
        if let Some(ref data) = current {
            ctx.stream_chunks += 1;
            ctx.stream_bytes += data.len() as u64;
        }

        Ok(current)
    }

    /// Phase 6: Log
    pub async fn run_log(&self, ctx: &RequestContext) {
        for p in &self.global {
            p.plugin.on_log(ctx).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::Plugin;
    use async_trait::async_trait;

    struct TrackPlugin { name: &'static str, prio: i32 }

    #[async_trait]
    impl Plugin for TrackPlugin {
        fn name(&self) -> &'static str { self.name }
        async fn on_access(&self, ctx: &mut RequestContext) -> Result<Action, GatewayError> {
            let mut order = ctx.get::<String>("order").cloned().unwrap_or_default();
            if !order.is_empty() { order.push(','); }
            order.push_str(self.name);
            ctx.set("order", order);
            Ok(Action::Continue)
        }
    }

    struct RejectPlugin;
    #[async_trait]
    impl Plugin for RejectPlugin {
        fn name(&self) -> &'static str { "reject" }
        async fn on_access(&self, _ctx: &mut RequestContext) -> Result<Action, GatewayError> {
            Err(GatewayError::forbidden("-1", "blocked"))
        }
    }

    #[tokio::test]
    async fn test_phase_ordering() {
        let pipeline = Pipeline::new(vec![
            PluginInstance { plugin: Box::new(TrackPlugin { name: "c", prio: 30 }), priority: 30, scope: PluginScope::Global },
            PluginInstance { plugin: Box::new(TrackPlugin { name: "a", prio: 10 }), priority: 10, scope: PluginScope::Global },
            PluginInstance { plugin: Box::new(TrackPlugin { name: "b", prio: 20 }), priority: 20, scope: PluginScope::Global },
        ]);
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        pipeline.run_access(&mut ctx).await.unwrap();
        assert_eq!(ctx.get::<String>("order"), Some(&"a,b,c".to_string()));
    }

    #[tokio::test]
    async fn test_short_circuit() {
        let pipeline = Pipeline::new(vec![
            PluginInstance { plugin: Box::new(TrackPlugin { name: "before", prio: 1 }), priority: 1, scope: PluginScope::Global },
            PluginInstance { plugin: Box::new(RejectPlugin), priority: 50, scope: PluginScope::Global },
            PluginInstance { plugin: Box::new(TrackPlugin { name: "after", prio: 100 }), priority: 100, scope: PluginScope::Global },
        ]);
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        assert!(pipeline.run_access(&mut ctx).await.is_err());
        assert_eq!(ctx.get::<String>("order"), Some(&"before".to_string()));
    }
}
