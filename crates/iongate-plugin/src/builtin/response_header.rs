//! Response header plugin — adds/removes/replaces response headers.
//!
//! Phase: PostProxy (on_post_proxy)
//!
//! Config:
//! ```yaml
//! config:
//!   add:
//!     X-Gateway: "iongate"
//!     X-Request-Id: "$request_id"
//!   remove: ["server", "x-powered-by"]
//! ```

use async_trait::async_trait;
use std::collections::HashMap;

use crate::context::RequestContext;
use crate::plugin::Plugin;
use iongate_core::error::GatewayError;

pub struct ResponseHeaderPlugin {
    /// Headers to add
    pub add: HashMap<String, String>,
    /// Headers to remove
    pub remove: Vec<String>,
}

impl Default for ResponseHeaderPlugin {
    fn default() -> Self {
        let mut add = HashMap::new();
        add.insert("x-gateway".into(), "iongate".into());
        Self { add, remove: vec![] }
    }
}

#[async_trait]
impl Plugin for ResponseHeaderPlugin {
    fn name(&self) -> &'static str { "response_header" }

    async fn on_post_proxy(
        &self,
        ctx: &mut RequestContext,
        _status: u16,
        _response_headers: &mut HashMap<String, String>,
    ) -> Result<(), GatewayError> {
        for (key, value) in &self.add {
            ctx.response_headers.insert(key.clone(), value.clone());
        }
        // Note: header removal needs to happen in the Pingora engine layer
        // since we don't have direct access to upstream response headers here.
        // We store removal requests in context for the engine to process.
        if !self.remove.is_empty() {
            let remove_list: Vec<serde_json::Value> = self.remove
                .iter()
                .map(|s| serde_json::Value::String(s.clone()))
                .collect();
            ctx.set("remove_response_headers", remove_list);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_add_headers() {
        let mut add = HashMap::new();
        add.insert("x-custom".into(), "test-value".into());
        add.insert("x-version".into(), "1.0".into());
        let plugin = ResponseHeaderPlugin { add, remove: vec![] };

        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        let mut headers = HashMap::new();
        plugin.on_post_proxy(&mut ctx, 200, &mut headers).await.unwrap();

        assert_eq!(ctx.response_headers.get("x-custom"), Some(&"test-value".to_string()));
        assert_eq!(ctx.response_headers.get("x-version"), Some(&"1.0".to_string()));
    }

    #[tokio::test]
    async fn test_default_gateway_header() {
        let plugin = ResponseHeaderPlugin::default();
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        let mut headers = HashMap::new();
        plugin.on_post_proxy(&mut ctx, 200, &mut headers).await.unwrap();

        assert_eq!(ctx.response_headers.get("x-gateway"), Some(&"iongate".to_string()));
    }

    #[tokio::test]
    async fn test_remove_headers_stored() {
        let plugin = ResponseHeaderPlugin {
            add: HashMap::new(),
            remove: vec!["server".into(), "x-powered-by".into()],
        };
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        let mut headers = HashMap::new();
        plugin.on_post_proxy(&mut ctx, 200, &mut headers).await.unwrap();

        let remove_list = ctx.get::<Vec<serde_json::Value>>("remove_response_headers").unwrap();
        assert_eq!(remove_list.len(), 2);
    }
}
