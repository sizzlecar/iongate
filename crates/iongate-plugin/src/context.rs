//! Per-request context — type-safe state bag for inter-plugin communication.

use std::any::{Any, TypeId};
use std::collections::HashMap;

/// Type-safe, extensible per-request context.
///
/// Plugins communicate through this context, not by direct dependency.
/// The core engine and plugin framework know nothing about the specific
/// keys stored here — that's entirely up to the plugins.
pub struct RequestContext {
    /// Request path (read-only after creation)
    pub path: String,
    /// HTTP method
    pub method: String,
    /// Query string (raw)
    pub query: Option<String>,
    /// Route ID (set by router)
    pub route_id: Option<String>,
    /// Resolved upstream service name
    pub upstream: Option<String>,
    /// Route metadata (from route config, e.g., auth_type)
    pub route_metadata: HashMap<String, serde_json::Value>,

    /// Request headers to forward (plugins can add/modify)
    pub request_headers: HashMap<String, String>,
    /// Response headers to add (plugins can add)
    pub response_headers: HashMap<String, String>,
    /// Request body (buffered for plugins that need it, e.g., sign verification)
    pub request_body: Option<Vec<u8>>,

    /// Whether a plugin has already sent a response (short-circuit)
    pub response_sent: bool,
    /// Whether response body should be fully buffered before delivering
    pub buffer_response: bool,

    /// Whether this is a streaming response (SSE, gRPC, chunked)
    pub streaming: bool,
    /// Number of response chunks sent
    pub stream_chunks: u64,
    /// Total bytes streamed
    pub stream_bytes: u64,
    /// Time of first chunk (for TTFT calculation)
    pub stream_start: Option<std::time::Instant>,

    // Type-erased key-value store for plugin-to-plugin communication
    store: HashMap<(&'static str, TypeId), Box<dyn Any + Send + Sync>>,
}

impl RequestContext {
    pub fn new(path: String, method: String, query: Option<String>) -> Self {
        Self {
            path, method, query,
            route_id: None,
            upstream: None,
            route_metadata: HashMap::new(),
            request_headers: HashMap::new(),
            response_headers: HashMap::new(),
            request_body: None,
            response_sent: false,
            buffer_response: false,
            streaming: false,
            stream_chunks: 0,
            stream_bytes: 0,
            stream_start: None,
            store: HashMap::new(),
        }
    }

    /// Store a typed value for downstream plugin consumption.
    pub fn set<T: Any + Send + Sync>(&mut self, key: &'static str, value: T) {
        self.store.insert((key, TypeId::of::<T>()), Box::new(value));
    }

    /// Retrieve a typed value set by an upstream plugin.
    pub fn get<T: Any + Send + Sync>(&self, key: &'static str) -> Option<&T> {
        self.store.get(&(key, TypeId::of::<T>())).and_then(|v| v.downcast_ref())
    }

    /// Get route metadata value as string
    pub fn route_meta_str(&self, key: &str) -> Option<&str> {
        self.route_metadata.get(key).and_then(|v| v.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_typed_store() {
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        ctx.set::<String>("aes_key", "1234567890abcdef".into());
        ctx.set::<i64>("user_id", 6308073);
        assert_eq!(ctx.get::<String>("aes_key").unwrap(), "1234567890abcdef");
        assert_eq!(ctx.get::<i64>("user_id"), Some(&6308073));
        assert_eq!(ctx.get::<bool>("missing"), None);
    }

    #[test]
    fn test_type_safety() {
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        ctx.set::<String>("key", "value".into());
        assert_eq!(ctx.get::<i64>("key"), None); // wrong type
    }

    #[test]
    fn test_route_metadata() {
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        ctx.route_metadata.insert("auth_type".into(), serde_json::json!("must_auth"));
        assert_eq!(ctx.route_meta_str("auth_type"), Some("must_auth"));
    }
}
