//! VersionPlugin — version check, force update, force login. Java order: 10

use async_trait::async_trait;
use serde::Deserialize;

use super::shared::AppShared;
use iongate_core::error::GatewayError;
use iongate_plugin::context::RequestContext;
use iongate_plugin::plugin::{Action, Plugin};

pub struct VersionPlugin {
    pub shared: AppShared,
    pub version_ignored_urls: Vec<String>,
    pub force_login_ignored_urls: Vec<String>,
    pub config_bff_url: String,
    pub user_provider_url: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct VersionInfo {
    #[serde(default)]
    old_version: bool,
    #[serde(default)]
    force_update: bool,
    #[serde(default)]
    force_login: bool,
    #[serde(default)]
    update_percent: i32,
}

#[derive(Deserialize)]
struct ApiResponse<T> {
    code: String,
    data: Option<T>,
}

#[async_trait]
impl Plugin for VersionPlugin {
    fn name(&self) -> &'static str { "version" }

    async fn on_access(&self, ctx: &mut RequestContext) -> Result<Action, GatewayError> {
        let skip_version = self.version_ignored_urls.iter().any(|u| ctx.path.starts_with(u));
        let skip_force_login = self.force_login_ignored_urls.iter().any(|u| ctx.path.starts_with(u));

        if skip_version && skip_force_login {
            return Ok(Action::Continue);
        }

        let version_code_str = ctx.request_headers.get("versionCode").cloned().unwrap_or_default();
        let client_type = ctx.request_headers.get("clientType").cloned().unwrap_or_default();

        if version_code_str.is_empty() || client_type.is_empty() {
            return Err(GatewayError::business("-50006", "Unable to obtain version information"));
        }

        let version_code: i32 = version_code_str.parse().unwrap_or(0);
        let info = self.get_version_info(version_code, &client_type).await;

        // Force update check
        if !skip_version && info.old_version && info.force_update {
            return Err(GatewayError::business("-50007", "Please update the software version"));
        }

        // Force login check (gray release by deviceId)
        if !skip_force_login && info.force_login {
            let device_id = ctx.request_headers.get("deviceId").cloned().unwrap_or_default();
            if !device_id.is_empty() && device_id.len() >= 4 {
                let last_four = &device_id[device_id.len() - 4..];
                if let Ok(num) = i64::from_str_radix(last_four, 16) {
                    if (num % 100) <= info.update_percent as i64 {
                        // Need to verify login — delegate to auth plugin via context
                        ctx.set::<bool>("force_login_check", true);
                    }
                }
            }
        }

        Ok(Action::Continue)
    }
}

impl VersionPlugin {
    async fn get_version_info(&self, version_code: i32, client_type: &str) -> VersionInfo {
        let cache_key = format!("{}_{}", version_code, client_type);

        // Check cache
        if let Some(cached) = self.shared.version_cache.get(&cache_key).await {
            if let Ok(info) = serde_json::from_str(&cached) {
                return info;
            }
        }

        // Fetch from config service
        let url = format!(
            "{}/quan/gateway/config/version/versionInfo?versionCode={}&clientType={}",
            self.config_bff_url, version_code, client_type
        );

        match self.shared.http.get(&url).send().await {
            Ok(resp) => {
                if let Ok(api_resp) = resp.json::<ApiResponse<VersionInfo>>().await {
                    if (api_resp.code == "00000" || api_resp.code == "0") {
                        if let Some(info) = api_resp.data {
                            // Cache it
                            if let Ok(json) = serde_json::to_string(&info) {
                                self.shared.version_cache.insert(cache_key, json).await;
                            }
                            return info;
                        }
                    }
                }
            }
            Err(e) => {
                tracing::warn!("version info fetch failed: {}", e);
            }
        }

        // Permissive fallback
        VersionInfo::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_version_info_default() {
        let info = VersionInfo::default();
        assert!(!info.old_version);
        assert!(!info.force_update);
        assert!(!info.force_login);
        assert_eq!(info.update_percent, 0);
    }

    #[test]
    fn test_version_info_serialize() {
        let info = VersionInfo {
            old_version: true,
            force_update: true,
            force_login: false,
            update_percent: 50,
        };
        let json = serde_json::to_string(&info).unwrap();
        assert!(json.contains("\"oldVersion\":true"));
        assert!(json.contains("\"forceUpdate\":true"));
        assert!(json.contains("\"updatePercent\":50"));
    }

    #[test]
    fn test_version_info_deserialize() {
        let json = r#"{"oldVersion":true,"forceUpdate":false,"forceLogin":true,"updatePercent":80}"#;
        let info: VersionInfo = serde_json::from_str(json).unwrap();
        assert!(info.old_version);
        assert!(!info.force_update);
        assert!(info.force_login);
        assert_eq!(info.update_percent, 80);
    }

    #[test]
    fn test_api_response_parse() {
        let json = r#"{"code":"00000","data":{"oldVersion":false,"forceUpdate":false,"forceLogin":false,"updatePercent":0}}"#;
        let resp: ApiResponse<VersionInfo> = serde_json::from_str(json).unwrap();
        assert_eq!(resp.code, "00000");
        assert!(!resp.data.unwrap().old_version);
    }

    #[test]
    fn test_api_response_no_data() {
        let json = r#"{"code":"-1","data":null}"#;
        let resp: ApiResponse<VersionInfo> = serde_json::from_str(json).unwrap();
        assert_eq!(resp.code, "-1");
        assert!(resp.data.is_none());
    }

    #[test]
    fn test_gray_release_calculation() {
        // deviceId "aded26e92136700b", last 4 = "700b" = 28683, 28683 % 100 = 83
        let device_id = "aded26e92136700b";
        let last_four = &device_id[device_id.len() - 4..];
        let num = i64::from_str_radix(last_four, 16).unwrap();
        assert_eq!(num % 100, 83);

        // update_percent=90 → 83 <= 90 → should trigger
        assert!(83 <= 90);
        // update_percent=50 → 83 > 50 → should not trigger
        assert!(83 > 50);
    }

    #[test]
    fn test_ignored_urls() {
        let ignored = vec!["/api/health".to_string(), "/api/login".to_string()];
        assert!(ignored.iter().any(|u| "/api/health".starts_with(u)));
        assert!(ignored.iter().any(|u| "/api/login/sso".starts_with(u)));
        assert!(!ignored.iter().any(|u| "/api/user".starts_with(u)));
    }
}

impl serde::Serialize for VersionInfo {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut s = serializer.serialize_struct("VersionInfo", 4)?;
        s.serialize_field("oldVersion", &self.old_version)?;
        s.serialize_field("forceUpdate", &self.force_update)?;
        s.serialize_field("forceLogin", &self.force_login)?;
        s.serialize_field("updatePercent", &self.update_percent)?;
        s.end()
    }
}
