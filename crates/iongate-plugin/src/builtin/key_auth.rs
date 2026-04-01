//! Key-Auth plugin — API key based authentication.
//!
//! Phase: Access (on_access)
//! Checks for a valid API key in a configurable header or query parameter.
//!
//! Config:
//! ```yaml
//! config:
//!   header: "X-API-Key"
//!   query: "api_key"
//!   keys:
//!     - key: "sk-abc123"
//!       consumer: "service-a"
//!     - key: "sk-def456"
//!       consumer: "service-b"
//! ```

use async_trait::async_trait;
use std::collections::HashMap;

use crate::context::RequestContext;
use crate::plugin::{Action, Plugin};
use iongate_core::error::GatewayError;

pub struct KeyAuthPlugin {
    /// Header name to check for API key
    pub header: String,
    /// Query parameter name (fallback)
    pub query_param: Option<String>,
    /// Valid keys mapped to consumer names
    pub keys: HashMap<String, String>,
}

impl Default for KeyAuthPlugin {
    fn default() -> Self {
        Self {
            header: "x-api-key".into(),
            query_param: Some("api_key".into()),
            keys: HashMap::new(),
        }
    }
}

#[async_trait]
impl Plugin for KeyAuthPlugin {
    fn name(&self) -> &'static str { "key_auth" }

    async fn on_access(&self, ctx: &mut RequestContext) -> Result<Action, GatewayError> {
        // Try header first
        let api_key = ctx.request_headers.get(&self.header).cloned()
            .or_else(|| {
                // Try query parameter
                self.query_param.as_ref().and_then(|param| {
                    ctx.query.as_ref().and_then(|q| {
                        q.split('&')
                            .find_map(|pair| {
                                let (k, v) = pair.split_once('=')?;
                                if k == param { Some(v.to_string()) } else { None }
                            })
                    })
                })
            });

        let api_key = match api_key {
            Some(k) if !k.is_empty() => k,
            _ => {
                return Err(GatewayError::business("-10001", "Missing API key"));
            }
        };

        match self.keys.get(&api_key) {
            Some(consumer) => {
                // Store consumer identity in context for downstream plugins
                ctx.set::<String>("consumer", consumer.clone());
                Ok(Action::Continue)
            }
            None => {
                Err(GatewayError::business("-10001", "Invalid API key"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugin_with_keys() -> KeyAuthPlugin {
        let mut keys = HashMap::new();
        keys.insert("sk-valid".into(), "test-consumer".into());
        KeyAuthPlugin { keys, ..Default::default() }
    }

    #[tokio::test]
    async fn test_valid_header_key() {
        let plugin = plugin_with_keys();
        let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
        ctx.request_headers.insert("x-api-key".into(), "sk-valid".into());

        assert!(plugin.on_access(&mut ctx).await.is_ok());
        assert_eq!(ctx.get::<String>("consumer"), Some(&"test-consumer".to_string()));
    }

    #[tokio::test]
    async fn test_valid_query_key() {
        let plugin = plugin_with_keys();
        let mut ctx = RequestContext::new("/api".into(), "GET".into(), Some("api_key=sk-valid".into()));

        assert!(plugin.on_access(&mut ctx).await.is_ok());
        assert_eq!(ctx.get::<String>("consumer"), Some(&"test-consumer".to_string()));
    }

    #[tokio::test]
    async fn test_invalid_key() {
        let plugin = plugin_with_keys();
        let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
        ctx.request_headers.insert("x-api-key".into(), "sk-wrong".into());

        let err = plugin.on_access(&mut ctx).await.unwrap_err();
        assert!(err.msg.contains("Invalid"));
    }

    #[tokio::test]
    async fn test_missing_key() {
        let plugin = plugin_with_keys();
        let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);

        let err = plugin.on_access(&mut ctx).await.unwrap_err();
        assert!(err.msg.contains("Missing"));
    }

    #[tokio::test]
    async fn test_header_takes_priority() {
        let plugin = plugin_with_keys();
        let mut ctx = RequestContext::new("/api".into(), "GET".into(), Some("api_key=sk-wrong".into()));
        ctx.request_headers.insert("x-api-key".into(), "sk-valid".into());

        assert!(plugin.on_access(&mut ctx).await.is_ok());
    }
}
