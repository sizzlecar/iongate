//! Request transform plugin — rename, add, remove request headers.
//!
//! Phase: PreRoute (on_pre_route)
//!
//! Supports:
//! - Header renaming: channel → clientType (Nginx proxy_set_header equivalent)
//! - Header adding: add static headers
//! - Header removing: strip headers before forwarding
//!
//! Config:
//! ```yaml
//! config:
//!   rename:
//!     channel: clientType
//!     buildCode: versionCode
//!     mobileId: deviceId
//!     sessionId: token
//!     appLanguage: lang
//!     zone: timezone
//!     aKey: aesKey
//!     signVal: sign
//!     curTime: currentTime
//!   add:
//!     x-request-id: "{{uuid}}"
//!   remove:
//!     - x-internal-debug
//! ```

use async_trait::async_trait;
use std::collections::HashMap;

use crate::context::RequestContext;
use crate::plugin::{Action, Plugin};
use iongate_core::error::GatewayError;

pub struct RequestTransformPlugin {
    /// Rename headers: old_name → new_name
    pub rename: HashMap<String, String>,
    /// Add static headers
    pub add: HashMap<String, String>,
    /// Remove headers
    pub remove: Vec<String>,
}

impl Default for RequestTransformPlugin {
    fn default() -> Self {
        Self {
            rename: HashMap::new(),
            add: HashMap::new(),
            remove: Vec::new(),
        }
    }
}

impl RequestTransformPlugin {
    /// Create from Nginx-style proxy_set_header mappings.
    /// Input format: vec![("clientType", "channel"), ("versionCode", "buildCode")]
    /// Meaning: set header "clientType" to the value of original header "channel"
    pub fn from_nginx_proxy_set_headers(mappings: Vec<(&str, &str)>) -> Self {
        let mut rename = HashMap::new();
        for (new_name, old_name) in mappings {
            rename.insert(old_name.to_lowercase(), new_name.to_lowercase());
        }
        Self { rename, ..Default::default() }
    }
}

#[async_trait]
impl Plugin for RequestTransformPlugin {
    fn name(&self) -> &'static str { "request_transform" }

    async fn on_pre_route(&self, ctx: &mut RequestContext) -> Result<Action, GatewayError> {
        // Rename: copy value from old key to new key, remove old
        let renames: Vec<(String, String, String)> = self.rename.iter()
            .filter_map(|(old, new)| {
                ctx.request_headers.get(old).map(|v| (old.clone(), new.clone(), v.clone()))
            })
            .collect();

        for (old_key, new_key, value) in renames {
            ctx.request_headers.remove(&old_key);
            ctx.request_headers.insert(new_key, value);
        }

        // Add static headers
        for (key, value) in &self.add {
            ctx.request_headers.insert(key.clone(), value.clone());
        }

        // Remove headers
        for key in &self.remove {
            ctx.request_headers.remove(key);
        }

        Ok(Action::Continue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_rename_headers() {
        let mut rename = HashMap::new();
        rename.insert("channel".into(), "clienttype".into());
        rename.insert("buildcode".into(), "versioncode".into());
        rename.insert("mobileid".into(), "deviceid".into());
        let plugin = RequestTransformPlugin { rename, ..Default::default() };

        let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
        ctx.request_headers.insert("channel".into(), "android_official".into());
        ctx.request_headers.insert("buildcode".into(), "31".into());
        ctx.request_headers.insert("mobileid".into(), "abc123".into());

        plugin.on_pre_route(&mut ctx).await.unwrap();

        assert_eq!(ctx.request_headers.get("clienttype"), Some(&"android_official".to_string()));
        assert_eq!(ctx.request_headers.get("versioncode"), Some(&"31".to_string()));
        assert_eq!(ctx.request_headers.get("deviceid"), Some(&"abc123".to_string()));
        // Old keys removed
        assert!(ctx.request_headers.get("channel").is_none());
        assert!(ctx.request_headers.get("buildcode").is_none());
    }

    #[tokio::test]
    async fn test_add_headers() {
        let mut add = HashMap::new();
        add.insert("x-gateway".into(), "iongate".into());
        add.insert("x-version".into(), "1.0".into());
        let plugin = RequestTransformPlugin { add, ..Default::default() };

        let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
        plugin.on_pre_route(&mut ctx).await.unwrap();

        assert_eq!(ctx.request_headers.get("x-gateway"), Some(&"iongate".to_string()));
        assert_eq!(ctx.request_headers.get("x-version"), Some(&"1.0".to_string()));
    }

    #[tokio::test]
    async fn test_remove_headers() {
        let plugin = RequestTransformPlugin {
            remove: vec!["x-debug".into(), "x-internal".into()],
            ..Default::default()
        };

        let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
        ctx.request_headers.insert("x-debug".into(), "true".into());
        ctx.request_headers.insert("x-internal".into(), "secret".into());
        ctx.request_headers.insert("x-keep".into(), "yes".into());

        plugin.on_pre_route(&mut ctx).await.unwrap();

        assert!(ctx.request_headers.get("x-debug").is_none());
        assert!(ctx.request_headers.get("x-internal").is_none());
        assert_eq!(ctx.request_headers.get("x-keep"), Some(&"yes".to_string()));
    }

    #[tokio::test]
    async fn test_nginx_proxy_set_headers() {
        let plugin = RequestTransformPlugin::from_nginx_proxy_set_headers(vec![
            ("clientType", "channel"),
            ("versionCode", "buildCode"),
            ("deviceId", "mobileId"),
            ("token", "sessionId"),
            ("lang", "appLanguage"),
            ("timezone", "zone"),
            ("aesKey", "aKey"),
            ("sign", "signVal"),
            ("currentTime", "curTime"),
        ]);

        let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
        ctx.request_headers.insert("channel".into(), "android_buscari".into());
        ctx.request_headers.insert("buildcode".into(), "31".into());
        ctx.request_headers.insert("mobileid".into(), "dev123".into());
        ctx.request_headers.insert("sessionid".into(), "eyJtoken".into());
        ctx.request_headers.insert("applanguage".into(), "en".into());
        ctx.request_headers.insert("zone".into(), "GMT+08:00".into());
        ctx.request_headers.insert("akey".into(), "encrypted_aes".into());
        ctx.request_headers.insert("signval".into(), "md5hash".into());
        ctx.request_headers.insert("curtime".into(), "1775039035313".into());

        plugin.on_pre_route(&mut ctx).await.unwrap();

        assert_eq!(ctx.request_headers.get("clienttype"), Some(&"android_buscari".to_string()));
        assert_eq!(ctx.request_headers.get("versioncode"), Some(&"31".to_string()));
        assert_eq!(ctx.request_headers.get("deviceid"), Some(&"dev123".to_string()));
        assert_eq!(ctx.request_headers.get("token"), Some(&"eyJtoken".to_string()));
        assert_eq!(ctx.request_headers.get("lang"), Some(&"en".to_string()));
        assert_eq!(ctx.request_headers.get("timezone"), Some(&"GMT+08:00".to_string()));
        assert_eq!(ctx.request_headers.get("aeskey"), Some(&"encrypted_aes".to_string()));
        assert_eq!(ctx.request_headers.get("sign"), Some(&"md5hash".to_string()));
        assert_eq!(ctx.request_headers.get("currenttime"), Some(&"1775039035313".to_string()));
    }

    #[tokio::test]
    async fn test_rename_nonexistent_header() {
        let mut rename = HashMap::new();
        rename.insert("missing".into(), "newname".into());
        let plugin = RequestTransformPlugin { rename, ..Default::default() };

        let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
        plugin.on_pre_route(&mut ctx).await.unwrap();
        assert!(ctx.request_headers.get("newname").is_none()); // no crash, just skip
    }

    #[tokio::test]
    async fn test_combined_operations() {
        let mut rename = HashMap::new();
        rename.insert("old-auth".into(), "authorization".into());
        let mut add = HashMap::new();
        add.insert("x-gateway".into(), "iongate".into());
        let plugin = RequestTransformPlugin {
            rename,
            add,
            remove: vec!["x-debug".into()],
        };

        let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
        ctx.request_headers.insert("old-auth".into(), "Bearer xyz".into());
        ctx.request_headers.insert("x-debug".into(), "true".into());

        plugin.on_pre_route(&mut ctx).await.unwrap();

        assert_eq!(ctx.request_headers.get("authorization"), Some(&"Bearer xyz".to_string()));
        assert_eq!(ctx.request_headers.get("x-gateway"), Some(&"iongate".to_string()));
        assert!(ctx.request_headers.get("old-auth").is_none());
        assert!(ctx.request_headers.get("x-debug").is_none());
    }
}
