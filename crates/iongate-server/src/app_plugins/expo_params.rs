//! ExpoExtraParamsPlugin — parses Expo-Extra-Params for RN hot-update. Java order: 5

use async_trait::async_trait;
use regex::Regex;

use super::shared::AppShared;
use iongate_core::error::GatewayError;
use iongate_plugin::context::RequestContext;
use iongate_plugin::plugin::{Action, Plugin};

pub struct ExpoParamsPlugin {
    pub shared: AppShared,
    pub paths: Vec<String>,
    pub header_name: String,
    pub device_id_key: String,
    pub token_key: String,
}

impl ExpoParamsPlugin {
    pub fn new(shared: AppShared) -> Self {
        Self {
            shared,
            paths: vec!["/quan/app/config/rn-package/manifest".into()],
            header_name: "Expo-Extra-Params".into(),
            device_id_key: "device-id".into(),
            token_key: "token".into(),
        }
    }
}

#[async_trait]
impl Plugin for ExpoParamsPlugin {
    fn name(&self) -> &'static str { "expo_params" }

    fn matches(&self, ctx: &RequestContext) -> bool {
        self.paths.iter().any(|p| ctx.path.starts_with(p))
    }

    async fn on_access(&self, ctx: &mut RequestContext) -> Result<Action, GatewayError> {
        let header_val = match ctx.request_headers.get(&self.header_name.to_lowercase()) {
            Some(v) if !v.is_empty() => v.clone(),
            _ => return Ok(Action::Continue),
        };

        // Extract device-id
        if let Some(device_id) = extract_value(&header_val, &self.device_id_key) {
            ctx.request_headers.insert("deviceId".into(), device_id);
        }

        // Extract token and resolve userId
        if let Some(token) = extract_value(&header_val, &self.token_key) {
            ctx.request_headers.insert("token".into(), token.clone());

            if let Some(user_id) = self.shared.lookup_user_id(&token).await {
                ctx.request_headers.insert("APP_AUTH_USER_ID".into(), user_id.to_string());
                ctx.set::<i64>("user_id", user_id);
            }
        }

        Ok(Action::Continue)
    }
}

fn extract_value(input: &str, key: &str) -> Option<String> {
    let pattern = format!(r#"{}="([^"]+)""#, regex::escape(key));
    let re = Regex::new(&pattern).ok()?;
    re.captures(input).and_then(|c| c.get(1).map(|m| m.as_str().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_device_id() {
        let header = r#"device-id="aded26e92136700b", token="eyJ0eXA""#;
        assert_eq!(extract_value(header, "device-id"), Some("aded26e92136700b".into()));
        assert_eq!(extract_value(header, "token"), Some("eyJ0eXA".into()));
    }

    #[test]
    fn test_extract_missing() {
        assert_eq!(extract_value("device-id=\"abc\"", "token"), None);
    }

    #[test]
    fn test_extract_empty() {
        assert_eq!(extract_value("", "device-id"), None);
    }
}
