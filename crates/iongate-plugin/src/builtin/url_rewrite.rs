//! URL rewrite plugin — rewrite request path before routing.
//!
//! Phase: PreRoute (on_pre_route)
//!
//! Supports:
//! - Exact prefix replacement: /old/path → /new/path
//! - Regex replacement: ^/api/v1/(.*) → /api/v2/$1
//!
//! Config:
//! ```yaml
//! config:
//!   rules:
//!     - pattern: "^/buscari/user/email/signin(.*)"
//!       replacement: "/quan/app/user/email/login$1"
//!     - pattern: "/old-api/"
//!       replacement: "/new-api/"
//! ```

use async_trait::async_trait;
use regex::Regex;

use crate::context::RequestContext;
use crate::plugin::{Action, Plugin};
use iongate_core::error::GatewayError;

/// A single rewrite rule
#[derive(Debug, Clone)]
pub struct RewriteRule {
    regex: Regex,
    replacement: String,
}

impl RewriteRule {
    pub fn new(pattern: &str, replacement: &str) -> Result<Self, String> {
        let regex = Regex::new(pattern).map_err(|e| format!("invalid regex '{}': {}", pattern, e))?;
        Ok(Self { regex, replacement: replacement.to_string() })
    }

    /// Apply rewrite. Returns Some(new_path) if matched, None if not.
    pub fn apply(&self, path: &str) -> Option<String> {
        if self.regex.is_match(path) {
            Some(self.regex.replace(path, self.replacement.as_str()).to_string())
        } else {
            None
        }
    }
}

pub struct UrlRewritePlugin {
    pub rules: Vec<RewriteRule>,
}

impl UrlRewritePlugin {
    pub fn new(rules: Vec<(String, String)>) -> Result<Self, String> {
        let mut compiled = Vec::new();
        for (pattern, replacement) in rules {
            compiled.push(RewriteRule::new(&pattern, &replacement)?);
        }
        Ok(Self { rules: compiled })
    }

    /// Parse rules from Nginx-style rewrite directives
    /// Format: "^/old(.*) /new$1"
    pub fn from_nginx_rewrites(rewrites: &[String]) -> Result<Self, String> {
        let mut rules = Vec::new();
        for line in rewrites {
            let parts: Vec<&str> = line.splitn(2, ' ').collect();
            if parts.len() == 2 {
                rules.push((parts[0].to_string(), parts[1].to_string()));
            }
        }
        Self::new(rules)
    }
}

#[async_trait]
impl Plugin for UrlRewritePlugin {
    fn name(&self) -> &'static str { "url_rewrite" }

    async fn on_pre_route(&self, ctx: &mut RequestContext) -> Result<Action, GatewayError> {
        for rule in &self.rules {
            if let Some(new_path) = rule.apply(&ctx.path) {
                tracing::debug!(
                    original = %ctx.path,
                    rewritten = %new_path,
                    "url rewritten"
                );
                ctx.path = new_path;
                break; // First match wins
            }
        }
        Ok(Action::Continue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_exact_prefix_rewrite() {
        let rule = RewriteRule::new("^/old-api/", "/new-api/").unwrap();
        assert_eq!(rule.apply("/old-api/users"), Some("/new-api/users".into()));
        assert_eq!(rule.apply("/other/path"), None);
    }

    #[test]
    fn test_regex_capture_group() {
        let rule = RewriteRule::new(r"^/buscari/user/email/signin(.*)", "/quan/app/user/email/login$1").unwrap();
        assert_eq!(
            rule.apply("/buscari/user/email/signin"),
            Some("/quan/app/user/email/login".into())
        );
        assert_eq!(
            rule.apply("/buscari/user/email/signin?redirect=home"),
            Some("/quan/app/user/email/login?redirect=home".into())
        );
    }

    #[test]
    fn test_nginx_style_rewrites() {
        let rewrites = vec![
            "^/buscari/config/appUpdate/check(.*) /quan/app/config/appUpdate/query$1".into(),
            "^/buscari/user/email/signup(.*) /quan/app/user/email/register$1".into(),
            "^/buscari/search/popularQueries(.*) /quan/app/search/hotSearch$1".into(),
        ];
        let plugin = UrlRewritePlugin::from_nginx_rewrites(&rewrites).unwrap();
        assert_eq!(plugin.rules.len(), 3);

        assert_eq!(
            plugin.rules[0].apply("/buscari/config/appUpdate/check"),
            Some("/quan/app/config/appUpdate/query".into())
        );
        assert_eq!(
            plugin.rules[1].apply("/buscari/user/email/signup?lang=en"),
            Some("/quan/app/user/email/register?lang=en".into())
        );
    }

    #[tokio::test]
    async fn test_plugin_rewrites_path() {
        let plugin = UrlRewritePlugin::new(vec![
            ("^/v1/(.*)".into(), "/v2/$1".into()),
        ]).unwrap();

        let mut ctx = RequestContext::new("/v1/users/123".into(), "GET".into(), None);
        plugin.on_pre_route(&mut ctx).await.unwrap();
        assert_eq!(ctx.path, "/v2/users/123");
    }

    #[tokio::test]
    async fn test_no_match_passthrough() {
        let plugin = UrlRewritePlugin::new(vec![
            ("^/v1/(.*)".into(), "/v2/$1".into()),
        ]).unwrap();

        let mut ctx = RequestContext::new("/api/users".into(), "GET".into(), None);
        plugin.on_pre_route(&mut ctx).await.unwrap();
        assert_eq!(ctx.path, "/api/users"); // unchanged
    }

    #[tokio::test]
    async fn test_first_match_wins() {
        let plugin = UrlRewritePlugin::new(vec![
            ("^/api/(.*)".into(), "/v1/$1".into()),
            ("^/api/(.*)".into(), "/v2/$1".into()),
        ]).unwrap();

        let mut ctx = RequestContext::new("/api/users".into(), "GET".into(), None);
        plugin.on_pre_route(&mut ctx).await.unwrap();
        assert_eq!(ctx.path, "/v1/users"); // first rule wins
    }

    #[test]
    fn test_real_nginx_rules() {
        // Rules from the production Nginx config
        let rules = vec![
            (r"^/buscari/tv/configuration/subtitles(.*)".into(), "/config/tv/domain/subtitles$1".into()),
            (r"^/buscari/user/info/getDetails(.*)".into(), "/quan/app/user/getUserInfo$1".into()),
            (r"^/buscari/user/session/refreshToken(.*)".into(), "/quan/app/user/token/renewalToken$1".into()),
            (r"^/buscari/user/logout(.*)".into(), "/quan/app/user/loginOut$1".into()),
            (r"^/buscari/search/relatedQueries(.*)".into(), "/quan/app/search/relatedSearch$1".into()),
            (r"^/buscari/search/labelsQuery(.*)".into(), "/quan/app/search/labelQuery$1".into()),
            (r"^/buscari/search/popularQueries(.*)".into(), "/quan/app/search/hotSearch$1".into()),
            (r"^/buscari/report/accessLog(.*)".into(), "/quan/app/report/access$1".into()),
        ];

        let plugin = UrlRewritePlugin::new(rules).unwrap();

        assert_eq!(plugin.rules[0].apply("/buscari/tv/configuration/subtitles?id=1"),
            Some("/config/tv/domain/subtitles?id=1".into()));
        assert_eq!(plugin.rules[3].apply("/buscari/user/logout"),
            Some("/quan/app/user/loginOut".into()));
        assert_eq!(plugin.rules[6].apply("/buscari/search/popularQueries"),
            Some("/quan/app/search/hotSearch".into()));
    }

    #[test]
    fn test_invalid_regex() {
        let result = RewriteRule::new("[invalid", "/replacement");
        assert!(result.is_err());
    }
}
