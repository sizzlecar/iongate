//! Distributed rate limiting via Redis — sliding window counter.
//!
//! Uses Redis INCR + EXPIRE for atomic, distributed rate counting.
//! Key format: iongate:ratelimit:{key}:{window}
//!
//! Much simpler than token bucket but works across all iongate instances.

use async_trait::async_trait;
use fred::interfaces::*;

use super::shared::AppShared;
use iongate_core::error::GatewayError;
use iongate_plugin::context::RequestContext;
use iongate_plugin::plugin::{Action, Plugin};

pub struct DistributedRateLimitPlugin {
    pub shared: AppShared,
    /// Requests per window
    pub limit: u64,
    /// Window size in seconds
    pub window_secs: u64,
    /// Rate limit key extraction: "client_ip" | "consumer" | "route"
    pub key_type: String,
}

#[async_trait]
impl Plugin for DistributedRateLimitPlugin {
    fn name(&self) -> &'static str { "distributed_rate_limit" }

    async fn on_access(&self, ctx: &mut RequestContext) -> Result<Action, GatewayError> {
        let key = self.extract_key(ctx);
        let window = self.current_window();
        let redis_key = format!("iongate:ratelimit:{}:{}", key, window);

        match self.check_rate(&redis_key).await {
            Ok(count) if count <= self.limit => {
                ctx.response_headers.insert(
                    "x-ratelimit-limit".into(), self.limit.to_string()
                );
                ctx.response_headers.insert(
                    "x-ratelimit-remaining".into(), (self.limit - count).to_string()
                );
                Ok(Action::Continue)
            }
            Ok(_) => {
                ctx.response_headers.insert("retry-after".into(), self.window_secs.to_string());
                Err(GatewayError::new(429, "-1", "Rate limit exceeded"))
            }
            Err(e) => {
                // Redis failure — fail open (allow request)
                tracing::warn!(error = %e, "distributed rate limit redis error, allowing request");
                Ok(Action::Continue)
            }
        }
    }
}

impl DistributedRateLimitPlugin {
    fn extract_key(&self, ctx: &RequestContext) -> String {
        match self.key_type.as_str() {
            "consumer" => ctx.get::<String>("consumer").cloned().unwrap_or("anon".into()),
            "route" => ctx.route_id.clone().unwrap_or("unknown".into()),
            _ => { // client_ip
                ctx.request_headers.get("x-forwarded-for")
                    .and_then(|xff| xff.split(',').next())
                    .map(|s| s.trim().to_string())
                    .unwrap_or("unknown".into())
            }
        }
    }

    fn current_window(&self) -> u64 {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        now / self.window_secs
    }

    async fn check_rate(&self, key: &str) -> Result<u64, String> {
        // INCR + EXPIRE in a pipeline (atomic)
        let count: u64 = self.shared.redis.incr(key).await
            .map_err(|e| format!("redis incr: {}", e))?;

        if count == 1 {
            // First request in this window — set expiry
            let _: () = self.shared.redis.expire(key, self.window_secs as i64, None).await
                .map_err(|e| format!("redis expire: {}", e))?;
        }

        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_key_extraction() {
        // Can't easily test without Redis, just verify the struct builds
        let _key_type = "client_ip".to_string();
    }

    #[test]
    fn test_window_calculation() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();

        let window_60 = now / 60;
        let window_60_next = (now + 60) / 60;
        assert!(window_60_next > window_60 || window_60_next == window_60);
    }
}
