//! Model router plugin — route AI requests to different model backends.
//!
//! Phase: Access (on_access)
//!
//! Routes based on:
//! - Request header (X-Model)
//! - Request body model field ({"model": "gpt-4"})
//! - Consumer tier (free → gpt-3.5, paid → gpt-4)
//! - Fallback chain (primary timeout → secondary)

use async_trait::async_trait;
use std::collections::HashMap;

use crate::context::RequestContext;
use crate::plugin::{Action, Plugin};
use iongate_core::error::GatewayError;

/// Model to upstream mapping
#[derive(Debug, Clone)]
pub struct ModelRoute {
    /// Upstream service name
    pub upstream: String,
    /// Weight for load balancing between models (0-100)
    pub weight: u32,
    /// Whether this is a fallback route
    pub fallback: bool,
}

pub struct ModelRouterPlugin {
    /// Model name → routes
    pub routes: HashMap<String, Vec<ModelRoute>>,
    /// Default model when none specified
    pub default_model: String,
    /// Header to check for model selection
    pub model_header: String,
}

impl Default for ModelRouterPlugin {
    fn default() -> Self {
        Self {
            routes: HashMap::new(),
            default_model: "default".into(),
            model_header: "x-model".into(),
        }
    }
}

#[async_trait]
impl Plugin for ModelRouterPlugin {
    fn name(&self) -> &'static str { "model_router" }

    async fn on_access(&self, ctx: &mut RequestContext) -> Result<Action, GatewayError> {
        // Determine model from header or request body
        let model = self.resolve_model(ctx);
        ctx.set::<String>("ai_model", model.clone());

        // Route to model-specific upstream
        if let Some(routes) = self.routes.get(&model) {
            let primary: Vec<&ModelRoute> = routes.iter().filter(|r| !r.fallback).collect();
            if let Some(route) = primary.first() {
                ctx.upstream = Some(route.upstream.clone());
            }

            // Store fallback upstreams in context
            let fallbacks: Vec<String> = routes.iter()
                .filter(|r| r.fallback)
                .map(|r| r.upstream.clone())
                .collect();
            if !fallbacks.is_empty() {
                ctx.set("ai_fallback_upstreams", fallbacks);
            }
        }

        Ok(Action::Continue)
    }
}

impl ModelRouterPlugin {
    fn resolve_model(&self, ctx: &RequestContext) -> String {
        // 1. Check header
        if let Some(model) = ctx.request_headers.get(&self.model_header) {
            if !model.is_empty() {
                return model.clone();
            }
        }

        // 2. Check request body for "model" field
        if let Some(body) = &ctx.request_body {
            if let Ok(json) = serde_json::from_slice::<serde_json::Value>(body) {
                if let Some(model) = json.get("model").and_then(|v| v.as_str()) {
                    return model.to_string();
                }
            }
        }

        // 3. Default
        self.default_model.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_plugin() -> ModelRouterPlugin {
        let mut routes = HashMap::new();
        routes.insert("gpt-4".into(), vec![
            ModelRoute { upstream: "openai-gpt4".into(), weight: 100, fallback: false },
            ModelRoute { upstream: "azure-gpt4".into(), weight: 100, fallback: true },
        ]);
        routes.insert("gpt-3.5-turbo".into(), vec![
            ModelRoute { upstream: "openai-gpt35".into(), weight: 100, fallback: false },
        ]);
        routes.insert("default".into(), vec![
            ModelRoute { upstream: "openai-gpt35".into(), weight: 100, fallback: false },
        ]);

        ModelRouterPlugin {
            routes,
            default_model: "default".into(),
            model_header: "x-model".into(),
        }
    }

    #[tokio::test]
    async fn test_route_by_header() {
        let plugin = make_plugin();
        let mut ctx = RequestContext::new("/v1/chat".into(), "POST".into(), None);
        ctx.request_headers.insert("x-model".into(), "gpt-4".into());

        plugin.on_access(&mut ctx).await.unwrap();
        assert_eq!(ctx.upstream, Some("openai-gpt4".into()));
        assert_eq!(ctx.get::<String>("ai_model"), Some(&"gpt-4".to_string()));
    }

    #[tokio::test]
    async fn test_route_by_body() {
        let plugin = make_plugin();
        let mut ctx = RequestContext::new("/v1/chat".into(), "POST".into(), None);
        ctx.request_body = Some(br#"{"model":"gpt-3.5-turbo","messages":[]}"#.to_vec());

        plugin.on_access(&mut ctx).await.unwrap();
        assert_eq!(ctx.upstream, Some("openai-gpt35".into()));
    }

    #[tokio::test]
    async fn test_default_model() {
        let plugin = make_plugin();
        let mut ctx = RequestContext::new("/v1/chat".into(), "POST".into(), None);

        plugin.on_access(&mut ctx).await.unwrap();
        assert_eq!(ctx.upstream, Some("openai-gpt35".into()));
    }

    #[tokio::test]
    async fn test_fallback_stored() {
        let plugin = make_plugin();
        let mut ctx = RequestContext::new("/v1/chat".into(), "POST".into(), None);
        ctx.request_headers.insert("x-model".into(), "gpt-4".into());

        plugin.on_access(&mut ctx).await.unwrap();
        let fallbacks = ctx.get::<Vec<String>>("ai_fallback_upstreams").unwrap();
        assert_eq!(fallbacks, &vec!["azure-gpt4".to_string()]);
    }

    #[tokio::test]
    async fn test_header_priority_over_body() {
        let plugin = make_plugin();
        let mut ctx = RequestContext::new("/v1/chat".into(), "POST".into(), None);
        ctx.request_headers.insert("x-model".into(), "gpt-4".into());
        ctx.request_body = Some(br#"{"model":"gpt-3.5-turbo"}"#.to_vec());

        plugin.on_access(&mut ctx).await.unwrap();
        assert_eq!(ctx.upstream, Some("openai-gpt4".into())); // header wins
    }
}
