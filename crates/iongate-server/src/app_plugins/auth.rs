//! AuthPlugin — JWT token validation + Redis userId lookup. Java order: 100

use async_trait::async_trait;

use super::shared::AppShared;
use iongate_core::error::GatewayError;
use iongate_crypto::jwt_util;
use iongate_plugin::context::RequestContext;
use iongate_plugin::plugin::{Action, Plugin};

pub struct AuthPlugin {
    pub shared: AppShared,
    pub ignored_urls: Vec<String>,
}

impl AuthPlugin {
    pub fn new(shared: AppShared, ignored_urls: Vec<String>) -> Self {
        Self { shared, ignored_urls }
    }
}

#[async_trait]
impl Plugin for AuthPlugin {
    fn name(&self) -> &'static str { "auth" }

    fn matches(&self, ctx: &RequestContext) -> bool {
        !self.ignored_urls.iter().any(|url| ctx.path.starts_with(url))
    }

    async fn on_access(&self, ctx: &mut RequestContext) -> Result<Action, GatewayError> {
        let must_auth = ctx.route_meta_str("auth_type") == Some("must_auth");

        // Require lang header
        let lang = ctx.request_headers.get("lang").cloned();
        if lang.as_deref().map_or(true, |l| l.is_empty()) {
            return Err(GatewayError::business("-10001", "请求头缺少lang"));
        }

        // Get token
        let token = ctx.request_headers.get("token").cloned();
        let token = match token.as_deref() {
            Some(t) if !t.is_empty() => t,
            _ => {
                if must_auth {
                    return Err(GatewayError::business("-10003", unauthorized_msg(lang.as_deref(), true)));
                }
                return Ok(Action::Continue);
            }
        };

        // Redis: lookup userId
        let user_id = self.shared.lookup_user_id(token).await;
        if must_auth && user_id.is_none() {
            return Err(GatewayError::business("-10003", unauthorized_msg(lang.as_deref(), false)));
        }

        // JWT: verify deviceId matches
        if must_auth {
            match jwt_util::verify(token) {
                Ok(claims) => {
                    let token_device_id = claims.device_id.unwrap_or_default();
                    let header_device_id = ctx.request_headers.get("deviceId").cloned().unwrap_or_default();

                    if header_device_id.is_empty() || token_device_id != header_device_id {
                        return Err(GatewayError::business("-10004", "deviceId illegal"));
                    }
                }
                Err(_) => {
                    return Err(GatewayError::business("-10003", unauthorized_msg(lang.as_deref(), false)));
                }
            }
        }

        // Set userId for downstream
        if let Some(uid) = user_id {
            ctx.request_headers.insert("APP_AUTH_USER_ID".into(), uid.to_string());
            ctx.set::<i64>("user_id", uid);
        }

        Ok(Action::Continue)
    }
}

fn unauthorized_msg(lang: Option<&str>, no_token: bool) -> String {
    match (lang.unwrap_or("en"), no_token) {
        ("zh_CN", true) => "未登录，请登录".into(),
        ("zh_TW", true) => "未登錄，請登入".into(),
        (_, true) => "Not logged in, please log in".into(),
        ("zh_CN", false) => "登录已经过期,请重新登录".into(),
        ("zh_TW", false) => "登入已經過期,請重新登入".into(),
        (_, false) => "Your login has expired. Please log in again".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_unauthorized_msg_i18n() {
        assert!(unauthorized_msg(Some("en"), true).contains("Not logged in"));
        assert!(unauthorized_msg(Some("zh_CN"), true).contains("未登录"));
        assert!(unauthorized_msg(Some("en"), false).contains("expired"));
        assert!(unauthorized_msg(Some("zh_CN"), false).contains("过期"));
    }
}
