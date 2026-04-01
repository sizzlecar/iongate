//! I18nPlugin — translates error messages in response. Java order: WRITE_RESPONSE-1

use async_trait::async_trait;
use std::collections::HashMap;

use iongate_core::error::GatewayError;
use iongate_plugin::context::RequestContext;
use iongate_plugin::plugin::Plugin;

const SUCCESS_CODE: &str = "00000";
const SUCCESS_CODE_ALT: &str = "0";
const DEFAULT_ERROR_MSG: &str = "Oops! Something went wrong! Seekee is working hard to restore it.";

pub struct I18nPlugin {
    /// locale -> (key -> message)
    pub messages: HashMap<String, HashMap<String, String>>,
}

impl I18nPlugin {
    pub fn new(messages: HashMap<String, HashMap<String, String>>) -> Self {
        Self { messages }
    }

    /// Load messages from .properties files in a directory
    pub fn from_dir(dir: &str) -> Self {
        let mut messages = HashMap::new();
        for locale in &["en", "zh_CN", "es", "pt", "ar", "tr"] {
            let path = format!("{}/msg_{}.properties", dir, locale);
            if let Ok(content) = std::fs::read_to_string(&path) {
                let map = parse_properties(&content);
                if !map.is_empty() {
                    messages.insert(locale.to_string(), map);
                }
            }
        }
        Self { messages }
    }
}

fn parse_properties(content: &str) -> HashMap<String, String> {
    content.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

#[async_trait]
impl Plugin for I18nPlugin {
    fn name(&self) -> &'static str { "i18n" }

    async fn on_response(
        &self,
        ctx: &mut RequestContext,
        body: Vec<u8>,
    ) -> Result<Vec<u8>, GatewayError> {
        let body_str = match std::str::from_utf8(&body) {
            Ok(s) => s,
            Err(_) => return Ok(body),
        };

        let mut json: serde_json::Value = match serde_json::from_str(body_str) {
            Ok(v) => v,
            Err(_) => return Ok(body),
        };

        let code = json.get("code").and_then(|c| c.as_str()).unwrap_or("");
        if code == SUCCESS_CODE || code == SUCCESS_CODE_ALT || code.is_empty() {
            return Ok(body);
        }

        // Resolve locale from lang header
        let lang = ctx.request_headers.get("lang").cloned().unwrap_or_else(|| "en".into());
        let locale = if lang.contains('-') {
            lang.split('-').next().unwrap_or("en").to_string()
        } else {
            lang
        };

        // Lookup i18n message
        let key = format!("ERROR{}", code);
        let locale_msgs = self.messages.get(&locale)
            .or_else(|| self.messages.get("en"));

        let new_msg = locale_msgs
            .and_then(|m| m.get(&key))
            .cloned()
            .unwrap_or_else(|| DEFAULT_ERROR_MSG.to_string());

        if let Some(obj) = json.as_object_mut() {
            obj.insert("msg".into(), serde_json::Value::String(new_msg));
        }

        Ok(serde_json::to_vec(&json).unwrap_or(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_messages() -> HashMap<String, HashMap<String, String>> {
        let mut msgs = HashMap::new();
        let mut en = HashMap::new();
        en.insert("ERROR-10001".into(), "param error".into());
        en.insert("ERROR-10003".into(), "login error".into());
        msgs.insert("en".into(), en);

        let mut es = HashMap::new();
        es.insert("ERROR-10001".into(), "error de parámetro".into());
        msgs.insert("es".into(), es);
        msgs
    }

    #[tokio::test]
    async fn test_translate_error() {
        let plugin = I18nPlugin::new(test_messages());
        let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
        ctx.request_headers.insert("lang".into(), "en".into());

        let body = br#"{"code":"-10001","msg":"original"}"#.to_vec();
        let result = plugin.on_response(&mut ctx, body).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&result).unwrap();
        assert_eq!(json["msg"], "param error");
    }

    #[tokio::test]
    async fn test_translate_spanish() {
        let plugin = I18nPlugin::new(test_messages());
        let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
        ctx.request_headers.insert("lang".into(), "es".into());

        let body = br#"{"code":"-10001","msg":"original"}"#.to_vec();
        let result = plugin.on_response(&mut ctx, body).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&result).unwrap();
        assert_eq!(json["msg"], "error de parámetro");
    }

    #[tokio::test]
    async fn test_success_passthrough() {
        let plugin = I18nPlugin::new(test_messages());
        let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
        ctx.request_headers.insert("lang".into(), "en".into());

        let body = br#"{"code":"0","msg":"ok","data":{}}"#.to_vec();
        let result = plugin.on_response(&mut ctx, body.clone()).await.unwrap();
        assert_eq!(result, body);
    }

    #[tokio::test]
    async fn test_unknown_code_default_msg() {
        let plugin = I18nPlugin::new(test_messages());
        let mut ctx = RequestContext::new("/api".into(), "GET".into(), None);
        ctx.request_headers.insert("lang".into(), "en".into());

        let body = br#"{"code":"-99999","msg":"original"}"#.to_vec();
        let result = plugin.on_response(&mut ctx, body).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&result).unwrap();
        assert_eq!(json["msg"], DEFAULT_ERROR_MSG);
    }

    #[test]
    fn test_parse_properties() {
        let content = "# comment\nERROR-10001=param error\nERROR-10003=login error\n";
        let map = parse_properties(content);
        assert_eq!(map.get("ERROR-10001"), Some(&"param error".to_string()));
    }
}
