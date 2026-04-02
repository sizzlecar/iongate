//! Request handlers for Admin API endpoints.

use iongate_config::store::Store;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Admin API response wrapper
#[derive(Serialize)]
pub struct ApiResponse<T: Serialize> {
    pub code: i32,
    pub message: String,
    pub data: Option<T>,
}

impl<T: Serialize> ApiResponse<T> {
    pub fn ok(data: T) -> Self {
        Self { code: 0, message: "success".into(), data: Some(data) }
    }

    pub fn error(code: i32, message: impl Into<String>) -> ApiResponse<()> {
        ApiResponse { code, message: message.into(), data: None }
    }
}

/// Route resource for Admin API
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct RouteResource {
    pub id: String,
    pub paths: Vec<String>,
    pub upstream: String,
    #[serde(default)]
    pub plugins: Vec<PluginRef>,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub metadata: serde_json::Value,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct PluginRef {
    pub name: String,
    #[serde(default)]
    pub config: serde_json::Value,
}

/// Upstream resource for Admin API
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct UpstreamResource {
    pub name: String,
    pub nodes: Vec<String>,
    #[serde(default)]
    pub strategy: String,
    #[serde(default)]
    pub timeout_ms: u64,
}

/// Gateway status
#[derive(Serialize)]
pub struct GatewayStatus {
    pub version: &'static str,
    pub uptime_secs: u64,
    pub route_count: usize,
    pub plugin_count: usize,
}

// ── CRUD operations using redb Store ────────────────────────────────

pub fn list_routes(store: &Store) -> Vec<RouteResource> {
    store.list_resources::<RouteResource>("route").unwrap_or_default()
}

pub fn get_route(store: &Store, id: &str) -> Option<RouteResource> {
    store.get_resource::<RouteResource>("route", id).ok().flatten()
}

pub fn put_route(store: &Store, route: &RouteResource) -> Result<(), String> {
    store.put_resource("route", &route.id, route)
        .map_err(|e| format!("store error: {}", e))
}

pub fn delete_route(store: &Store, id: &str) -> bool {
    store.delete(&format!("route/{}", id)).unwrap_or(false)
}

pub fn list_upstreams(store: &Store) -> Vec<UpstreamResource> {
    store.list_resources::<UpstreamResource>("upstream").unwrap_or_default()
}

pub fn put_upstream(store: &Store, upstream: &UpstreamResource) -> Result<(), String> {
    store.put_resource("upstream", &upstream.name, upstream)
        .map_err(|e| format!("store error: {}", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_route_crud() {
        let store = Store::in_memory().unwrap();
        let route = RouteResource {
            id: "user-api".into(),
            paths: vec!["/api/user/**".into()],
            upstream: "user-svc".into(),
            plugins: vec![PluginRef { name: "auth".into(), config: serde_json::json!({"type": "must_auth"}) }],
            priority: 10,
            metadata: serde_json::Value::Null,
        };

        // Create
        put_route(&store, &route).unwrap();

        // Read
        let loaded = get_route(&store, "user-api").unwrap();
        assert_eq!(loaded.upstream, "user-svc");
        assert_eq!(loaded.plugins.len(), 1);

        // List
        let all = list_routes(&store);
        assert_eq!(all.len(), 1);

        // Delete
        assert!(delete_route(&store, "user-api"));
        assert!(get_route(&store, "user-api").is_none());
    }

    #[test]
    fn test_upstream_crud() {
        let store = Store::in_memory().unwrap();
        let upstream = UpstreamResource {
            name: "user-svc".into(),
            nodes: vec!["10.0.0.1:8080".into(), "10.0.0.2:8080".into()],
            strategy: "round_robin".into(),
            timeout_ms: 3000,
        };

        put_upstream(&store, &upstream).unwrap();
        let all = list_upstreams(&store);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].nodes.len(), 2);
    }

    #[test]
    fn test_api_response() {
        let resp = ApiResponse::ok(vec!["a", "b"]);
        let json = serde_json::to_string(&resp).unwrap();
        assert!(json.contains("success"));
        assert!(json.contains("[\"a\",\"b\"]"));
    }
}
