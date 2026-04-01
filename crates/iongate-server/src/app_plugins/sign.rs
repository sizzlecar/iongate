//! SignPlugin — request signature verification with hierarchical RSA key selection.
//!
//! Key selection order (matching Java AppClientTypePublicKeyProperties):
//! 1. channel[clientType].special (exact versionCode match)
//! 2. channel[clientType].specialList (minVersionCode, sorted desc)
//! 3. channel[clientType].defalutKeyPair (note: typo preserved from Java)
//! 4. Global default private key

use async_trait::async_trait;
use std::collections::HashMap;

use iongate_core::error::GatewayError;
use iongate_crypto::sign as sign_util;
use iongate_plugin::context::RequestContext;
use iongate_plugin::plugin::{Action, Plugin};

use crate::app_plugins::spring_compat::parser::{
    AppKeyConfig, ChannelKeyConfig, KeyPairConfig,
};

pub struct SignPlugin {
    pub white_list: Vec<String>,
    pub expire_minutes: i64,
    pub default_private_key: String,
    pub app_key_config: AppKeyConfig,
}

impl SignPlugin {
    /// Select the RSA private key based on clientType and versionCode.
    /// Replicates Java AppClientTypePublicKeyProperties.getKeyPair() logic exactly.
    fn select_private_key(&self, client_type: Option<&str>, version_code: Option<i32>) -> &str {
        let client_type = match client_type {
            Some(ct) if !ct.is_empty() => ct,
            _ => return &self.default_private_key,
        };
        let version_code = version_code.unwrap_or(0);

        if let Some(channel) = self.app_key_config.channel.get(client_type) {
            if version_code >= channel.min_version_code {
                if let Some(key) = self.select_from_channel(channel, version_code) {
                    return key;
                }
            }
        }

        // Fallback to app-level key, then global default
        if !self.app_key_config.private_key.is_empty() {
            &self.app_key_config.private_key
        } else {
            &self.default_private_key
        }
    }

    fn select_from_channel<'a>(&'a self, channel: &'a ChannelKeyConfig, version_code: i32) -> Option<&'a str> {
        // 1. Exact versionCode match in special list
        for special in &channel.special {
            if special.version_code == version_code {
                return Some(&special.private_key);
            }
        }

        // 2. specialList: find first where versionCode >= minVersionCode (sorted desc)
        let mut sorted: Vec<_> = channel.special_list.iter().collect();
        sorted.sort_by(|a, b| b.min_version_code.cmp(&a.min_version_code));
        for kp in sorted {
            if version_code >= kp.min_version_code {
                return Some(&kp.private_key);
            }
        }

        // 3. Channel default (note: "defalut" typo matches Java config key)
        channel.default_key_pair.as_ref().map(|kp| kp.private_key.as_str())
    }
}

#[async_trait]
impl Plugin for SignPlugin {
    fn name(&self) -> &'static str { "sign" }

    fn matches(&self, ctx: &RequestContext) -> bool {
        if ctx.request_headers.get("content-type")
            .map_or(false, |ct| ct.contains("multipart/form-data"))
        {
            return false;
        }
        !self.white_list.iter().any(|url| ctx.path.starts_with(url))
    }

    async fn on_pre_proxy(
        &self,
        ctx: &mut RequestContext,
        body: &mut Option<Vec<u8>>,
    ) -> Result<Action, GatewayError> {
        let aes_key_header = ctx.request_headers.get("aeskey").cloned().unwrap_or_default();
        let sign_header = ctx.request_headers.get("sign").cloned().unwrap_or_default();
        let timestamp_str = ctx.request_headers.get("currenttime").cloned().unwrap_or_default();

        if aes_key_header.is_empty() {
            return Err(GatewayError::forbidden("-10002", "aesKey empty"));
        }
        if sign_header.is_empty() {
            return Err(GatewayError::forbidden("-10002", "sign empty"));
        }
        if timestamp_str.is_empty() {
            return Err(GatewayError::forbidden("-10002", "timestamp empty"));
        }

        // Check timestamp freshness
        let timestamp: i64 = timestamp_str.parse()
            .map_err(|_| GatewayError::forbidden("-10002", "timestamp parse error"))?;
        let max_age_ms = self.expire_minutes * 60 * 1000;
        if !sign_util::check_timestamp(timestamp, max_age_ms) {
            return Err(GatewayError::forbidden("-10002", "request expired"));
        }

        // Select RSA key based on clientType + versionCode
        let client_type = ctx.request_headers.get("clienttype").map(|s| s.as_str());
        let version_code: Option<i32> = ctx.request_headers.get("versioncode")
            .and_then(|s| s.parse().ok());
        let private_key = self.select_private_key(client_type, version_code);

        if private_key.is_empty() {
            return Err(GatewayError::forbidden("-10002", "no RSA key configured"));
        }

        // Build params JSON string
        let params_json = if ctx.method.eq_ignore_ascii_case("GET") {
            let query = ctx.query.as_deref().unwrap_or("");
            sign_util::query_string_to_json(query)
        } else {
            match body {
                Some(b) => String::from_utf8_lossy(b).to_string(),
                None => "{}".to_string(),
            }
        };

        // Verify signature
        let verified = sign_util::verify_sign(
            &params_json,
            &aes_key_header,
            &sign_header,
            &timestamp_str,
            private_key,
        ).map_err(|e| GatewayError::forbidden("-10002", format!("sign error: {}", e)))?;

        if !verified {
            return Err(GatewayError::forbidden("-10002", "sign mismatch"));
        }

        // Decrypt AES key for response encryption
        let aes_key = iongate_crypto::rsa_util::decrypt_aes_key(&aes_key_header, private_key)
            .map_err(|e| GatewayError::forbidden("-10002", format!("aesKey decrypt: {}", e)))?;
        ctx.set::<String>("aes_key", aes_key);

        Ok(Action::Continue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_plugins::spring_compat::parser::SpecialKeyConfig;
    use crate::app_plugins::spring_compat::parser::SpecialListKeyConfig;

    fn make_plugin() -> SignPlugin {
        let mut channel = HashMap::new();
        channel.insert("android_official".to_string(), ChannelKeyConfig {
            min_version_code: 1,
            default_key_pair: Some(KeyPairConfig {
                public_key: "chan-default-pub".into(),
                private_key: "chan-default-priv".into(),
            }),
            special: vec![
                SpecialKeyConfig {
                    version_code: 150,
                    public_key: "special-150-pub".into(),
                    private_key: "special-150-priv".into(),
                },
            ],
            special_list: vec![
                SpecialListKeyConfig {
                    min_version_code: 200,
                    public_key: "sl-200-pub".into(),
                    private_key: "sl-200-priv".into(),
                },
                SpecialListKeyConfig {
                    min_version_code: 100,
                    public_key: "sl-100-pub".into(),
                    private_key: "sl-100-priv".into(),
                },
            ],
        });

        SignPlugin {
            white_list: vec!["/api/health".into()],
            expire_minutes: 5,
            default_private_key: "global-priv".into(),
            app_key_config: AppKeyConfig {
                public_key: "app-pub".into(),
                private_key: "app-priv".into(),
                channel,
            },
        }
    }

    #[test]
    fn test_select_special_exact() {
        let plugin = make_plugin();
        assert_eq!(plugin.select_private_key(Some("android_official"), Some(150)), "special-150-priv");
    }

    #[test]
    fn test_select_special_list() {
        let plugin = make_plugin();
        // versionCode 210 >= 200 -> sl-200
        assert_eq!(plugin.select_private_key(Some("android_official"), Some(210)), "sl-200-priv");
        // versionCode 130: not special, not >= 200, but >= 100 -> sl-100
        assert_eq!(plugin.select_private_key(Some("android_official"), Some(130)), "sl-100-priv");
    }

    #[test]
    fn test_select_channel_default() {
        let plugin = make_plugin();
        // versionCode 50: >= minVersionCode(1), not special, not in specialList range -> channel default
        assert_eq!(plugin.select_private_key(Some("android_official"), Some(50)), "chan-default-priv");
    }

    #[test]
    fn test_select_unknown_client_type() {
        let plugin = make_plugin();
        assert_eq!(plugin.select_private_key(Some("ios"), Some(100)), "app-priv");
    }

    #[test]
    fn test_select_no_client_type() {
        let plugin = make_plugin();
        assert_eq!(plugin.select_private_key(None, None), "global-priv");
    }

    #[test]
    fn test_whitelist() {
        let plugin = make_plugin();
        let ctx = RequestContext::new("/api/health".into(), "GET".into(), None);
        assert!(!plugin.matches(&ctx));
        let ctx2 = RequestContext::new("/api/user".into(), "GET".into(), None);
        assert!(plugin.matches(&ctx2));
    }

    #[test]
    fn test_skip_multipart() {
        let plugin = make_plugin();
        let mut ctx = RequestContext::new("/api/upload".into(), "POST".into(), None);
        ctx.request_headers.insert("content-type".into(), "multipart/form-data; boundary=xxx".into());
        assert!(!plugin.matches(&ctx));
    }
}
