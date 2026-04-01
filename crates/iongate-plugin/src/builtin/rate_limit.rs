//! Rate limiting plugin — token bucket per client IP.
//!
//! Phase: Access (on_access)
//!
//! Config:
//! ```yaml
//! config:
//!   rate: 100        # requests per second
//!   burst: 200       # max burst size
//!   key: "client_ip" # rate limit key: client_ip | consumer | route
//! ```

use async_trait::async_trait;
use moka::sync::Cache;
use std::sync::Arc;
use std::time::Instant;

use crate::context::RequestContext;
use crate::plugin::{Action, Plugin};
use iongate_core::error::GatewayError;

pub struct RateLimitPlugin {
    /// Requests per second
    pub rate: f64,
    /// Max burst
    pub burst: u32,
    /// Rate limit key type
    pub key_type: RateLimitKey,
    /// Token buckets per key
    buckets: Arc<Cache<String, TokenBucket>>,
}

#[derive(Debug, Clone)]
pub enum RateLimitKey {
    ClientIp,
    Consumer,
    Route,
}

impl Default for RateLimitKey {
    fn default() -> Self { Self::ClientIp }
}

#[derive(Debug, Clone)]
struct TokenBucket {
    tokens: f64,
    last_refill: Instant,
    rate: f64,
    burst: f64,
}

impl TokenBucket {
    fn new(rate: f64, burst: u32) -> Self {
        Self {
            tokens: burst as f64,
            last_refill: Instant::now(),
            rate,
            burst: burst as f64,
        }
    }

    fn try_consume(&mut self) -> bool {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_refill).as_secs_f64();
        self.tokens = (self.tokens + elapsed * self.rate).min(self.burst);
        self.last_refill = now;

        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

impl RateLimitPlugin {
    pub fn new(rate: f64, burst: u32, key_type: RateLimitKey) -> Self {
        Self {
            rate,
            burst,
            key_type,
            buckets: Arc::new(Cache::builder().max_capacity(100_000).build()),
        }
    }

    fn extract_key(&self, ctx: &RequestContext) -> String {
        match self.key_type {
            RateLimitKey::ClientIp => {
                ctx.request_headers
                    .get("x-forwarded-for")
                    .and_then(|xff| xff.split(',').next())
                    .map(|s| s.trim().to_string())
                    .unwrap_or_else(|| "unknown".into())
            }
            RateLimitKey::Consumer => {
                ctx.get::<String>("consumer")
                    .cloned()
                    .unwrap_or_else(|| "anonymous".into())
            }
            RateLimitKey::Route => {
                ctx.route_id.clone().unwrap_or_else(|| "unknown".into())
            }
        }
    }
}

#[async_trait]
impl Plugin for RateLimitPlugin {
    fn name(&self) -> &'static str { "rate_limit" }

    async fn on_access(&self, ctx: &mut RequestContext) -> Result<Action, GatewayError> {
        let key = self.extract_key(ctx);
        let rate = self.rate;
        let burst = self.burst;

        let mut bucket = self.buckets
            .get_with(key.clone(), || TokenBucket::new(rate, burst));

        if bucket.try_consume() {
            self.buckets.insert(key, bucket);
            Ok(Action::Continue)
        } else {
            self.buckets.insert(key, bucket);
            ctx.response_headers.insert("retry-after".into(), "1".into());
            Err(GatewayError::new(429, "-1", "Rate limit exceeded"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_under_limit() {
        let plugin = RateLimitPlugin::new(10.0, 10, RateLimitKey::ClientIp);
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        ctx.request_headers.insert("x-forwarded-for".into(), "1.2.3.4".into());

        // Should allow up to burst size
        for _ in 0..10 {
            assert!(plugin.on_access(&mut ctx).await.is_ok());
        }
    }

    #[tokio::test]
    async fn test_over_limit() {
        let plugin = RateLimitPlugin::new(1.0, 2, RateLimitKey::ClientIp);
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        ctx.request_headers.insert("x-forwarded-for".into(), "1.2.3.4".into());

        // Consume burst
        assert!(plugin.on_access(&mut ctx).await.is_ok());
        assert!(plugin.on_access(&mut ctx).await.is_ok());
        // Third should fail
        let err = plugin.on_access(&mut ctx).await.unwrap_err();
        assert_eq!(err.status, 429);
    }

    #[tokio::test]
    async fn test_different_ips_independent() {
        let plugin = RateLimitPlugin::new(1.0, 1, RateLimitKey::ClientIp);

        let mut ctx1 = RequestContext::new("/test".into(), "GET".into(), None);
        ctx1.request_headers.insert("x-forwarded-for".into(), "1.1.1.1".into());

        let mut ctx2 = RequestContext::new("/test".into(), "GET".into(), None);
        ctx2.request_headers.insert("x-forwarded-for".into(), "2.2.2.2".into());

        assert!(plugin.on_access(&mut ctx1).await.is_ok());
        assert!(plugin.on_access(&mut ctx2).await.is_ok());
        // Both consumed their single token
        assert!(plugin.on_access(&mut ctx1).await.is_err());
        assert!(plugin.on_access(&mut ctx2).await.is_err());
    }

    #[tokio::test]
    async fn test_refill() {
        let plugin = RateLimitPlugin::new(1000.0, 1, RateLimitKey::ClientIp);
        let mut ctx = RequestContext::new("/test".into(), "GET".into(), None);
        ctx.request_headers.insert("x-forwarded-for".into(), "1.2.3.4".into());

        assert!(plugin.on_access(&mut ctx).await.is_ok());
        assert!(plugin.on_access(&mut ctx).await.is_err());
        // Wait a tiny bit for refill (rate=1000/s, so 1ms = 1 token)
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        assert!(plugin.on_access(&mut ctx).await.is_ok());
    }
}
