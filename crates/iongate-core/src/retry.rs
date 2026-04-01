//! Retry policy — configurable retry for failed upstream requests.
//!
//! Supports:
//! - Max retries count
//! - Retryable status codes (502, 503, 504)
//! - Retryable on connection error
//! - Backoff between retries

use std::time::Duration;

/// Retry configuration
#[derive(Debug, Clone, serde::Deserialize)]
pub struct RetryConfig {
    /// Maximum number of retries (0 = no retry)
    #[serde(default)]
    pub max_retries: u32,
    /// HTTP status codes that trigger a retry
    #[serde(default = "default_retryable_statuses")]
    pub retryable_statuses: Vec<u16>,
    /// Whether to retry on connection errors
    #[serde(default = "default_true")]
    pub retry_on_connect_error: bool,
    /// Backoff between retries (milliseconds)
    #[serde(default = "default_backoff_ms")]
    pub backoff_ms: u64,
    /// Whether to retry on a different upstream instance
    #[serde(default = "default_true")]
    pub retry_next_upstream: bool,
}

impl Default for RetryConfig {
    fn default() -> Self {
        Self {
            max_retries: 1,
            retryable_statuses: default_retryable_statuses(),
            retry_on_connect_error: true,
            backoff_ms: 100,
            retry_next_upstream: true,
        }
    }
}

fn default_retryable_statuses() -> Vec<u16> { vec![502, 503, 504] }
fn default_true() -> bool { true }
fn default_backoff_ms() -> u64 { 100 }

/// Retry decision
#[derive(Debug, PartialEq)]
pub enum RetryDecision {
    /// Do not retry
    NoRetry,
    /// Retry on the same upstream
    RetrySame,
    /// Retry on a different upstream instance
    RetryNext,
}

/// Evaluate whether a request should be retried
pub fn should_retry(
    config: &RetryConfig,
    attempt: u32,
    status: Option<u16>,
    is_connect_error: bool,
) -> RetryDecision {
    if attempt >= config.max_retries {
        return RetryDecision::NoRetry;
    }

    if is_connect_error && config.retry_on_connect_error {
        return if config.retry_next_upstream {
            RetryDecision::RetryNext
        } else {
            RetryDecision::RetrySame
        };
    }

    if let Some(status) = status {
        if config.retryable_statuses.contains(&status) {
            return if config.retry_next_upstream {
                RetryDecision::RetryNext
            } else {
                RetryDecision::RetrySame
            };
        }
    }

    RetryDecision::NoRetry
}

/// Get backoff duration for a retry attempt (with exponential backoff)
pub fn backoff_duration(config: &RetryConfig, attempt: u32) -> Duration {
    let base = config.backoff_ms;
    let multiplier = 2u64.pow(attempt.min(5)); // Cap at 2^5 = 32x
    Duration::from_millis(base * multiplier)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_no_retry_on_success() {
        let config = RetryConfig::default();
        assert_eq!(
            should_retry(&config, 0, Some(200), false),
            RetryDecision::NoRetry
        );
    }

    #[test]
    fn test_retry_on_502() {
        let config = RetryConfig::default();
        assert_eq!(
            should_retry(&config, 0, Some(502), false),
            RetryDecision::RetryNext
        );
    }

    #[test]
    fn test_retry_on_503() {
        let config = RetryConfig::default();
        assert_eq!(
            should_retry(&config, 0, Some(503), false),
            RetryDecision::RetryNext
        );
    }

    #[test]
    fn test_no_retry_on_400() {
        let config = RetryConfig::default();
        assert_eq!(
            should_retry(&config, 0, Some(400), false),
            RetryDecision::NoRetry
        );
    }

    #[test]
    fn test_retry_on_connect_error() {
        let config = RetryConfig::default();
        assert_eq!(
            should_retry(&config, 0, None, true),
            RetryDecision::RetryNext
        );
    }

    #[test]
    fn test_max_retries_exceeded() {
        let config = RetryConfig { max_retries: 1, ..Default::default() };
        assert_eq!(
            should_retry(&config, 0, Some(502), false),
            RetryDecision::RetryNext
        );
        assert_eq!(
            should_retry(&config, 1, Some(502), false),
            RetryDecision::NoRetry // exceeded
        );
    }

    #[test]
    fn test_no_retry_when_disabled() {
        let config = RetryConfig { max_retries: 0, ..Default::default() };
        assert_eq!(
            should_retry(&config, 0, Some(502), false),
            RetryDecision::NoRetry
        );
    }

    #[test]
    fn test_backoff_exponential() {
        let config = RetryConfig { backoff_ms: 100, ..Default::default() };
        assert_eq!(backoff_duration(&config, 0), Duration::from_millis(100));
        assert_eq!(backoff_duration(&config, 1), Duration::from_millis(200));
        assert_eq!(backoff_duration(&config, 2), Duration::from_millis(400));
        assert_eq!(backoff_duration(&config, 3), Duration::from_millis(800));
    }

    #[test]
    fn test_backoff_capped() {
        let config = RetryConfig { backoff_ms: 100, ..Default::default() };
        // attempt=10 should still cap at 2^5
        assert_eq!(backoff_duration(&config, 10), Duration::from_millis(3200));
    }

    #[test]
    fn test_retry_same_upstream() {
        let config = RetryConfig {
            retry_next_upstream: false,
            ..Default::default()
        };
        assert_eq!(
            should_retry(&config, 0, Some(502), false),
            RetryDecision::RetrySame
        );
    }
}
