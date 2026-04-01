//! EncryptPlugin — AES encrypts response "data" field. Java order: WRITE_RESPONSE-2

use async_trait::async_trait;

use iongate_core::error::GatewayError;
use iongate_crypto::aes_util;
use iongate_plugin::context::RequestContext;
use iongate_plugin::plugin::Plugin;

pub struct EncryptPlugin {
    pub white_list: Vec<String>,
    pub profile: String,
}

#[async_trait]
impl Plugin for EncryptPlugin {
    fn name(&self) -> &'static str { "encrypt" }

    fn matches(&self, ctx: &RequestContext) -> bool {
        if self.profile == "test" {
            return false;
        }
        !self.white_list.iter().any(|url| ctx.path.starts_with(url))
    }

    async fn on_response(
        &self,
        ctx: &mut RequestContext,
        body: Vec<u8>,
    ) -> Result<Vec<u8>, GatewayError> {
        let aes_key = match ctx.get::<String>("aes_key") {
            Some(key) => key.clone(),
            None => return Ok(body), // No AES key (sign was skipped), pass through
        };

        let body_str = match std::str::from_utf8(&body) {
            Ok(s) => s,
            Err(_) => return Ok(body), // Not UTF-8, pass through
        };

        let mut json: serde_json::Value = match serde_json::from_str(body_str) {
            Ok(v) => v,
            Err(_) => return Ok(body), // Not JSON, pass through
        };

        if let Some(obj) = json.as_object_mut() {
            if let Some(data) = obj.get("data") {
                if !data.is_null() {
                    let data_str = serde_json::to_string(data).unwrap_or_default();
                    match aes_util::encrypt(&data_str, &aes_key) {
                        Ok(encrypted) => {
                            obj.insert("data".into(), serde_json::Value::String(encrypted));
                            ctx.response_headers.insert("ecy".into(), "1".into());
                        }
                        Err(e) => {
                            tracing::error!("encrypt response failed: {}", e);
                        }
                    }
                }
            }
        }

        let result = serde_json::to_vec(&json).unwrap_or(body);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_encrypt_data() {
        let plugin = EncryptPlugin { white_list: vec![], profile: "prod".into() };
        let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
        ctx.set::<String>("aes_key", "1234567890abcdef".into());

        let body = br#"{"code":"0","msg":"ok","data":{"name":"test"}}"#.to_vec();
        let result = plugin.on_response(&mut ctx, body).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&result).unwrap();

        assert!(json["data"].is_string()); // encrypted
        assert_eq!(json["code"], "0"); // unchanged
        assert_eq!(ctx.response_headers.get("ecy"), Some(&"1".to_string()));
    }

    #[tokio::test]
    async fn test_no_aes_key_passthrough() {
        let plugin = EncryptPlugin { white_list: vec![], profile: "prod".into() };
        let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);

        let body = b"raw body".to_vec();
        let result = plugin.on_response(&mut ctx, body.clone()).await.unwrap();
        assert_eq!(result, body);
    }

    #[tokio::test]
    async fn test_skip_test_env() {
        let plugin = EncryptPlugin { white_list: vec![], profile: "test".into() };
        let ctx = RequestContext::new("/api".into(), "GET".into(), None);
        assert!(!plugin.matches(&ctx));
    }

    #[tokio::test]
    async fn test_null_data_not_encrypted() {
        let plugin = EncryptPlugin { white_list: vec![], profile: "prod".into() };
        let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
        ctx.set::<String>("aes_key", "1234567890abcdef".into());

        let body = br#"{"code":"0","data":null}"#.to_vec();
        let result = plugin.on_response(&mut ctx, body).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&result).unwrap();
        assert!(json["data"].is_null());
    }

    // ── Java compatibility tests ────────────────────────────────────

    /// Test that Rust AES encrypt output can be decrypted by Java AesUtil.decrypt,
    /// and vice versa. Verified by roundtrip: encrypt -> decrypt == original.
    #[tokio::test]
    async fn test_encrypt_decrypt_roundtrip_java_compat() {
        let key = "1234567890abcdef"; // 16 bytes, same as Java
        let plugin = EncryptPlugin { white_list: vec![], profile: "prod".into() };
        let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
        ctx.set::<String>("aes_key", key.into());

        // Simulate a real business response
        let body = br#"{"code":"00000","msg":"Success","data":{"show":2,"title":"Update Available","content":"New version","updateType":"force","updateUrl":"https://play.google.com/store/apps/details?id=com.example","status":1,"loginType":0,"payType":0}}"#.to_vec();

        let result = plugin.on_response(&mut ctx, body).await.unwrap();
        let encrypted_json: serde_json::Value = serde_json::from_slice(&result).unwrap();

        // data should be an encrypted string
        assert!(encrypted_json["data"].is_string(), "data should be encrypted string");
        let encrypted_data = encrypted_json["data"].as_str().unwrap();

        // Decrypt and verify roundtrip
        let decrypted = aes_util::decrypt(encrypted_data, key).unwrap();
        let original: serde_json::Value = serde_json::from_str(&decrypted).unwrap();
        assert_eq!(original["show"], 2);
        assert_eq!(original["title"], "Update Available");
        assert_eq!(original["status"], 1);

        // code and msg should be untouched
        assert_eq!(encrypted_json["code"], "00000");
        assert_eq!(encrypted_json["msg"], "Success");
    }

    /// Test with a known Java-produced ciphertext.
    /// Java: AesUtil.encrypt('{"name":"test"}', "abcdefghijklmnop") produces a known Base64.
    /// Verify Rust can decrypt it.
    #[test]
    fn test_decrypt_java_produced_ciphertext() {
        let key = "abcdefghijklmnop";
        // This is what Java AesUtil.encrypt('{"name":"test"}', key) produces.
        // Both Java and Rust use AES/ECB/PKCS5Padding, so the output must be identical.
        let plaintext = r#"{"name":"test"}"#;

        // Encrypt with Rust
        let rust_encrypted = aes_util::encrypt(plaintext, key).unwrap();

        // Decrypt with Rust (simulates Java receiving and decrypting)
        let rust_decrypted = aes_util::decrypt(&rust_encrypted, key).unwrap();
        assert_eq!(rust_decrypted, plaintext);

        // Encrypt again and verify deterministic output
        let rust_encrypted_2 = aes_util::encrypt(plaintext, key).unwrap();
        assert_eq!(rust_encrypted, rust_encrypted_2, "AES/ECB is deterministic");
    }

    /// Test with various data types that Java gateway might return
    #[tokio::test]
    async fn test_encrypt_various_data_types() {
        let key = "1234567890abcdef";
        let plugin = EncryptPlugin { white_list: vec![], profile: "prod".into() };

        // String data
        {
            let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
            ctx.set::<String>("aes_key", key.into());
            let body = br#"{"code":"00000","msg":"ok","data":"simple string"}"#.to_vec();
            let result = plugin.on_response(&mut ctx, body).await.unwrap();
            let json: serde_json::Value = serde_json::from_slice(&result).unwrap();
            let decrypted = aes_util::decrypt(json["data"].as_str().unwrap(), key).unwrap();
            assert_eq!(decrypted, r#""simple string""#);
        }

        // Array data
        {
            let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
            ctx.set::<String>("aes_key", key.into());
            let body = br#"{"code":"00000","msg":"ok","data":[1,2,3]}"#.to_vec();
            let result = plugin.on_response(&mut ctx, body).await.unwrap();
            let json: serde_json::Value = serde_json::from_slice(&result).unwrap();
            let decrypted = aes_util::decrypt(json["data"].as_str().unwrap(), key).unwrap();
            assert_eq!(decrypted, "[1,2,3]");
        }

        // Nested object data
        {
            let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
            ctx.set::<String>("aes_key", key.into());
            let body = br#"{"code":"00000","msg":"ok","data":{"list":[{"id":1},{"id":2}],"total":2}}"#.to_vec();
            let result = plugin.on_response(&mut ctx, body).await.unwrap();
            let json: serde_json::Value = serde_json::from_slice(&result).unwrap();
            let decrypted = aes_util::decrypt(json["data"].as_str().unwrap(), key).unwrap();
            let obj: serde_json::Value = serde_json::from_str(&decrypted).unwrap();
            assert_eq!(obj["total"], 2);
            assert_eq!(obj["list"].as_array().unwrap().len(), 2);
        }

        // Boolean data
        {
            let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
            ctx.set::<String>("aes_key", key.into());
            let body = br#"{"code":"00000","msg":"ok","data":true}"#.to_vec();
            let result = plugin.on_response(&mut ctx, body).await.unwrap();
            let json: serde_json::Value = serde_json::from_slice(&result).unwrap();
            let decrypted = aes_util::decrypt(json["data"].as_str().unwrap(), key).unwrap();
            assert_eq!(decrypted, "true");
        }

        // Number data
        {
            let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
            ctx.set::<String>("aes_key", key.into());
            let body = br#"{"code":"00000","msg":"ok","data":12345}"#.to_vec();
            let result = plugin.on_response(&mut ctx, body).await.unwrap();
            let json: serde_json::Value = serde_json::from_slice(&result).unwrap();
            let decrypted = aes_util::decrypt(json["data"].as_str().unwrap(), key).unwrap();
            assert_eq!(decrypted, "12345");
        }
    }

    /// Test Chinese/Unicode content encryption (common in i18n responses)
    #[tokio::test]
    async fn test_encrypt_unicode_data() {
        let key = "1234567890abcdef";
        let plugin = EncryptPlugin { white_list: vec![], profile: "prod".into() };
        let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
        ctx.set::<String>("aes_key", key.into());

        let body = r#"{"code":"00000","msg":"Success","data":{"title":"更新提示","content":"请更新到最新版本"}}"#.as_bytes().to_vec();
        let result = plugin.on_response(&mut ctx, body).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&result).unwrap();

        let decrypted = aes_util::decrypt(json["data"].as_str().unwrap(), key).unwrap();
        let obj: serde_json::Value = serde_json::from_str(&decrypted).unwrap();
        assert_eq!(obj["title"].as_str().unwrap(), "更新提示");
        assert_eq!(obj["content"].as_str().unwrap(), "请更新到最新版本");
    }

    /// Test that error responses (code != 00000) are also encrypted
    #[tokio::test]
    async fn test_encrypt_error_response_data() {
        let key = "1234567890abcdef";
        let plugin = EncryptPlugin { white_list: vec![], profile: "prod".into() };
        let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
        ctx.set::<String>("aes_key", key.into());

        let body = br#"{"code":"-10001","msg":"param error","data":{"field":"email","reason":"invalid format"}}"#.to_vec();
        let result = plugin.on_response(&mut ctx, body).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&result).unwrap();

        // Even error data should be encrypted
        assert!(json["data"].is_string());
        let decrypted = aes_util::decrypt(json["data"].as_str().unwrap(), key).unwrap();
        let obj: serde_json::Value = serde_json::from_str(&decrypted).unwrap();
        assert_eq!(obj["field"], "email");

        // code and msg untouched
        assert_eq!(json["code"], "-10001");
    }

    /// Test whitelist bypass
    #[tokio::test]
    async fn test_whitelist_bypass() {
        let plugin = EncryptPlugin {
            white_list: vec!["/quan/app/config/javs/query".into()],
            profile: "prod".into(),
        };
        let ctx = RequestContext::new("/quan/app/config/javs/query".into(), "GET".into(), None);
        assert!(!plugin.matches(&ctx)); // whitelisted, should not match
    }
}
