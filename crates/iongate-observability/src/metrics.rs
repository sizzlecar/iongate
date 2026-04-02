//! Prometheus metrics for iongate.
//!
//! Automatically tracks:
//! - Request count by route, method, status
//! - Request latency histogram
//! - Plugin execution time per phase
//! - Active connections
//! - Upstream health

use once_cell::sync::Lazy;
use prometheus::{
    self, Encoder, HistogramOpts, HistogramVec, IntCounterVec, IntGauge, Opts, Registry,
    TextEncoder,
};

/// Global metrics registry
static REGISTRY: Lazy<Registry> = Lazy::new(Registry::new);

/// Total requests counter: labels = [route, method, status]
static REQUEST_TOTAL: Lazy<IntCounterVec> = Lazy::new(|| {
    let opts = Opts::new("iongate_requests_total", "Total number of requests processed");
    let counter = IntCounterVec::new(opts, &["route", "method", "status"]).unwrap();
    REGISTRY.register(Box::new(counter.clone())).unwrap();
    counter
});

/// Request duration histogram: labels = [route, method]
static REQUEST_DURATION: Lazy<HistogramVec> = Lazy::new(|| {
    let opts = HistogramOpts::new(
        "iongate_request_duration_seconds",
        "Request duration in seconds",
    )
    .buckets(vec![
        0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
    ]);
    let histogram = HistogramVec::new(opts, &["route", "method"]).unwrap();
    REGISTRY.register(Box::new(histogram.clone())).unwrap();
    histogram
});

/// Plugin execution time: labels = [plugin, phase]
static PLUGIN_DURATION: Lazy<HistogramVec> = Lazy::new(|| {
    let opts = HistogramOpts::new(
        "iongate_plugin_duration_seconds",
        "Plugin execution duration in seconds",
    )
    .buckets(vec![
        0.0001, 0.0005, 0.001, 0.005, 0.01, 0.05, 0.1, 0.5, 1.0,
    ]);
    let histogram = HistogramVec::new(opts, &["plugin", "phase"]).unwrap();
    REGISTRY.register(Box::new(histogram.clone())).unwrap();
    histogram
});

/// Active connections gauge
static ACTIVE_CONNECTIONS: Lazy<IntGauge> = Lazy::new(|| {
    let gauge = IntGauge::new("iongate_active_connections", "Number of active connections").unwrap();
    REGISTRY.register(Box::new(gauge.clone())).unwrap();
    gauge
});

/// Upstream errors counter: labels = [upstream]
static UPSTREAM_ERRORS: Lazy<IntCounterVec> = Lazy::new(|| {
    let opts = Opts::new("iongate_upstream_errors_total", "Total upstream errors");
    let counter = IntCounterVec::new(opts, &["upstream"]).unwrap();
    REGISTRY.register(Box::new(counter.clone())).unwrap();
    counter
});

// ── Public API ──────────────────────────────────────────────────────

/// Record a completed request
pub fn record_request(route: &str, method: &str, status: u16, duration_secs: f64) {
    REQUEST_TOTAL
        .with_label_values(&[route, method, &status.to_string()])
        .inc();
    REQUEST_DURATION
        .with_label_values(&[route, method])
        .observe(duration_secs);
}

/// Record plugin execution time
pub fn record_plugin(plugin: &str, phase: &str, duration_secs: f64) {
    PLUGIN_DURATION
        .with_label_values(&[plugin, phase])
        .observe(duration_secs);
}

/// Increment active connections
pub fn connection_opened() {
    ACTIVE_CONNECTIONS.inc();
}

/// Decrement active connections
pub fn connection_closed() {
    ACTIVE_CONNECTIONS.dec();
}

/// Record an upstream error
pub fn record_upstream_error(upstream: &str) {
    UPSTREAM_ERRORS.with_label_values(&[upstream]).inc();
}

// ── AI Gateway Metrics ──────────────────────────────────────────────

/// AI token counter: labels = [model, direction(input/output), consumer]
static AI_TOKENS: Lazy<IntCounterVec> = Lazy::new(|| {
    let opts = Opts::new("iongate_ai_tokens_total", "Total AI tokens processed");
    let counter = IntCounterVec::new(opts, &["model", "direction", "consumer"]).unwrap();
    REGISTRY.register(Box::new(counter.clone())).unwrap();
    counter
});

/// Time to first token: labels = [model]
static AI_TTFT: Lazy<HistogramVec> = Lazy::new(|| {
    let opts = HistogramOpts::new("iongate_ai_ttft_seconds", "Time to first token")
        .buckets(vec![0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0]);
    let histogram = HistogramVec::new(opts, &["model"]).unwrap();
    REGISTRY.register(Box::new(histogram.clone())).unwrap();
    histogram
});

/// Stream duration: labels = [model]
static AI_STREAM_DURATION: Lazy<HistogramVec> = Lazy::new(|| {
    let opts = HistogramOpts::new("iongate_ai_stream_duration_seconds", "AI stream duration")
        .buckets(vec![0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0]);
    let histogram = HistogramVec::new(opts, &["model"]).unwrap();
    REGISTRY.register(Box::new(histogram.clone())).unwrap();
    histogram
});

/// Record AI token usage
pub fn record_ai_tokens(model: &str, direction: &str, consumer: &str, count: u64) {
    AI_TOKENS.with_label_values(&[model, direction, consumer]).inc_by(count);
}

/// Record time to first token
pub fn record_ai_ttft(model: &str, ttft_secs: f64) {
    AI_TTFT.with_label_values(&[model]).observe(ttft_secs);
}

/// Record AI stream duration
pub fn record_ai_stream_duration(model: &str, duration_secs: f64) {
    AI_STREAM_DURATION.with_label_values(&[model]).observe(duration_secs);
}

/// Render all metrics in Prometheus text format
pub fn render() -> String {
    let encoder = TextEncoder::new();
    let metric_families = REGISTRY.gather();
    let mut buffer = Vec::new();
    encoder.encode(&metric_families, &mut buffer).unwrap_or_default();
    String::from_utf8(buffer).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_record_request() {
        record_request("user-api", "GET", 200, 0.05);
        record_request("user-api", "GET", 200, 0.03);
        record_request("user-api", "POST", 500, 1.2);

        let output = render();
        assert!(output.contains("iongate_requests_total"));
        assert!(output.contains("iongate_request_duration_seconds"));
    }

    #[test]
    fn test_record_plugin() {
        record_plugin("auth", "access", 0.001);
        record_plugin("sign", "pre_proxy", 0.005);

        let output = render();
        assert!(output.contains("iongate_plugin_duration_seconds"));
    }

    #[test]
    fn test_connections() {
        connection_opened();
        connection_opened();
        connection_closed();

        let output = render();
        assert!(output.contains("iongate_active_connections"));
    }

    #[test]
    fn test_render_format() {
        record_request("test", "GET", 200, 0.01);
        let output = render();
        // Prometheus text format: metric_name{labels} value
        assert!(output.contains("# HELP"));
        assert!(output.contains("# TYPE"));
    }
}
