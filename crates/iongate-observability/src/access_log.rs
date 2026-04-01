//! Structured access log — JSON format compatible with ELK/Loki/Datadog.

use serde::Serialize;
use std::time::Instant;
use tracing::info;

#[derive(Serialize)]
pub struct AccessLogEntry {
    pub timestamp: String,
    pub method: String,
    pub path: String,
    pub status: u16,
    pub route: String,
    pub upstream: String,
    pub upstream_addr: String,
    pub latency_ms: u64,
    pub request_size: u64,
    pub response_size: u64,
    pub client_ip: String,
    pub user_id: String,
    pub consumer: String,
}

impl AccessLogEntry {
    pub fn emit(&self) {
        info!(
            target: "access_log",
            method = %self.method,
            path = %self.path,
            status = self.status,
            route = %self.route,
            upstream = %self.upstream,
            latency_ms = self.latency_ms,
            client_ip = %self.client_ip,
            user_id = %self.user_id,
            "{}",
            serde_json::to_string(self).unwrap_or_default()
        );
    }
}

/// Timer helper for measuring request latency
pub struct RequestTimer {
    start: Instant,
}

impl RequestTimer {
    pub fn start() -> Self {
        Self { start: Instant::now() }
    }

    pub fn elapsed_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    pub fn elapsed_secs(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_request_timer() {
        let timer = RequestTimer::start();
        std::thread::sleep(std::time::Duration::from_millis(10));
        assert!(timer.elapsed_ms() >= 10);
        assert!(timer.elapsed_secs() >= 0.01);
    }

    #[test]
    fn test_access_log_serialize() {
        let entry = AccessLogEntry {
            timestamp: "2026-04-01T00:00:00Z".into(),
            method: "GET".into(),
            path: "/api/user".into(),
            status: 200,
            route: "user-api".into(),
            upstream: "user-svc".into(),
            upstream_addr: "10.0.0.1:8080".into(),
            latency_ms: 42,
            request_size: 256,
            response_size: 1024,
            client_ip: "1.2.3.4".into(),
            user_id: "12345".into(),
            consumer: "app-android".into(),
        };
        let json = serde_json::to_string(&entry).unwrap();
        assert!(json.contains("user-api"));
        assert!(json.contains("42"));
    }
}
