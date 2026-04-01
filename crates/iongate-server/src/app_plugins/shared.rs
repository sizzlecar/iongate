//! Shared state for app gateway plugins — Redis client, HTTP client, GeoIP reader.

use fred::clients::Client;
use fred::interfaces::*;
use fred::types::config::Config as RedisConfig;
use maxminddb::Reader;
use moka::future::Cache;
use std::sync::Arc;
use std::time::Duration;

/// Shared resources accessible by all app gateway plugins.
#[derive(Clone)]
pub struct AppShared {
    pub redis: Arc<Client>,
    pub http: reqwest::Client,
    pub geoip: Option<Arc<Reader<Vec<u8>>>>,
    pub version_cache: Cache<String, String>,
}

impl AppShared {
    pub async fn new(redis_url: &str, geoip_path: Option<&str>) -> Result<Self, Box<dyn std::error::Error>> {
        // Redis
        let redis_config = RedisConfig::from_url(redis_url)?;
        let redis = Client::new(redis_config, None, None, None);
        redis.connect();
        redis.wait_for_connect().await?;
        tracing::info!("redis connected: {}", redis_url);

        // HTTP client
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(3))
            .pool_max_idle_per_host(20)
            .no_proxy()
            .build()?;

        // GeoIP
        let geoip = geoip_path.and_then(|path| {
            match Reader::open_readfile(path) {
                Ok(reader) => {
                    tracing::info!("geoip loaded: {}", path);
                    Some(Arc::new(reader))
                }
                Err(e) => {
                    tracing::warn!("geoip load failed: {}: {}", path, e);
                    None
                }
            }
        });

        let version_cache = Cache::builder()
            .max_capacity(10_000)
            .time_to_live(Duration::from_secs(60))
            .build();

        Ok(Self {
            redis: Arc::new(redis),
            http,
            geoip,
            version_cache,
        })
    }

    /// Lookup userId from Redis by token. Key: APP_TOKENS_{token}
    pub async fn lookup_user_id(&self, token: &str) -> Option<i64> {
        let key = format!("APP_TOKENS_{}", token);
        let result: Result<Option<String>, _> = self.redis.get(&key).await;
        result.ok().flatten().and_then(|s| s.parse().ok())
    }
}
