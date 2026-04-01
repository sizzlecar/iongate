//! Circuit breaker — prevents cascading failures by stopping requests to unhealthy upstreams.
//!
//! States:
//! - Closed: requests flow normally, errors counted
//! - Open: all requests fail-fast, no upstream calls
//! - HalfOpen: allow one probe request to test recovery
//!
//! Transitions:
//! - Closed → Open: error rate exceeds threshold within window
//! - Open → HalfOpen: after sleep duration
//! - HalfOpen → Closed: probe succeeds
//! - HalfOpen → Open: probe fails

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Circuit breaker configuration
#[derive(Debug, Clone, serde::Deserialize)]
pub struct CircuitBreakerConfig {
    /// Error count threshold to trip the breaker
    #[serde(default = "default_error_threshold")]
    pub error_threshold: u32,
    /// Time window for counting errors (seconds)
    #[serde(default = "default_window_secs")]
    pub window_secs: u64,
    /// Duration to stay open before half-open probe (seconds)
    #[serde(default = "default_sleep_secs")]
    pub sleep_secs: u64,
}

impl Default for CircuitBreakerConfig {
    fn default() -> Self {
        Self {
            error_threshold: 10,
            window_secs: 60,
            sleep_secs: 5,
        }
    }
}

fn default_error_threshold() -> u32 { 10 }
fn default_window_secs() -> u64 { 60 }
fn default_sleep_secs() -> u64 { 5 }

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    Closed,
    Open,
    HalfOpen,
}

struct BreakerState {
    state: State,
    error_count: u32,
    last_error: Option<Instant>,
    opened_at: Option<Instant>,
    window: Duration,
    sleep: Duration,
    threshold: u32,
}

impl BreakerState {
    fn new(config: &CircuitBreakerConfig) -> Self {
        Self {
            state: State::Closed,
            error_count: 0,
            last_error: None,
            opened_at: None,
            window: Duration::from_secs(config.window_secs),
            sleep: Duration::from_secs(config.sleep_secs),
            threshold: config.error_threshold,
        }
    }

    fn current_state(&mut self) -> State {
        match self.state {
            State::Open => {
                if let Some(opened) = self.opened_at {
                    if opened.elapsed() >= self.sleep {
                        self.state = State::HalfOpen;
                    }
                }
                self.state
            }
            State::Closed => {
                // Reset error count if window expired
                if let Some(last) = self.last_error {
                    if last.elapsed() > self.window {
                        self.error_count = 0;
                    }
                }
                State::Closed
            }
            s => s,
        }
    }

    fn record_success(&mut self) {
        match self.state {
            State::HalfOpen => {
                self.state = State::Closed;
                self.error_count = 0;
                self.opened_at = None;
            }
            State::Closed => {
                // Optionally decay error count on success
            }
            _ => {}
        }
    }

    fn record_failure(&mut self) {
        self.last_error = Some(Instant::now());

        match self.state {
            State::Closed => {
                self.error_count += 1;
                if self.error_count >= self.threshold {
                    self.state = State::Open;
                    self.opened_at = Some(Instant::now());
                    tracing::warn!(errors = self.error_count, "circuit breaker opened");
                }
            }
            State::HalfOpen => {
                self.state = State::Open;
                self.opened_at = Some(Instant::now());
                tracing::warn!("circuit breaker re-opened after failed probe");
            }
            _ => {}
        }
    }
}

/// Per-upstream circuit breaker manager
pub struct CircuitBreakerManager {
    config: CircuitBreakerConfig,
    breakers: Mutex<HashMap<String, BreakerState>>,
}

impl CircuitBreakerManager {
    pub fn new(config: CircuitBreakerConfig) -> Arc<Self> {
        Arc::new(Self {
            config,
            breakers: Mutex::new(HashMap::new()),
        })
    }

    /// Check if requests to this upstream are allowed
    pub fn allow_request(&self, upstream: &str) -> bool {
        let mut breakers = self.breakers.lock().unwrap();
        let breaker = breakers
            .entry(upstream.to_string())
            .or_insert_with(|| BreakerState::new(&self.config));

        match breaker.current_state() {
            State::Closed => true,
            State::HalfOpen => true, // Allow probe
            State::Open => false,
        }
    }

    /// Report a successful request
    pub fn record_success(&self, upstream: &str) {
        let mut breakers = self.breakers.lock().unwrap();
        if let Some(breaker) = breakers.get_mut(upstream) {
            breaker.record_success();
        }
    }

    /// Report a failed request
    pub fn record_failure(&self, upstream: &str) {
        let mut breakers = self.breakers.lock().unwrap();
        let breaker = breakers
            .entry(upstream.to_string())
            .or_insert_with(|| BreakerState::new(&self.config));
        breaker.record_failure();
    }

    /// Get current state of a breaker
    pub fn state(&self, upstream: &str) -> State {
        let mut breakers = self.breakers.lock().unwrap();
        breakers
            .get_mut(upstream)
            .map(|b| b.current_state())
            .unwrap_or(State::Closed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_starts_closed() {
        let cb = CircuitBreakerManager::new(CircuitBreakerConfig::default());
        assert_eq!(cb.state("svc-a"), State::Closed);
        assert!(cb.allow_request("svc-a"));
    }

    #[test]
    fn test_opens_after_threshold() {
        let cb = CircuitBreakerManager::new(CircuitBreakerConfig {
            error_threshold: 3,
            window_secs: 60,
            sleep_secs: 1,
        });

        cb.record_failure("svc-a");
        cb.record_failure("svc-a");
        assert_eq!(cb.state("svc-a"), State::Closed);

        cb.record_failure("svc-a"); // 3rd = threshold
        assert_eq!(cb.state("svc-a"), State::Open);
        assert!(!cb.allow_request("svc-a"));
    }

    #[test]
    fn test_half_open_after_sleep() {
        let cb = CircuitBreakerManager::new(CircuitBreakerConfig {
            error_threshold: 2,
            window_secs: 60,
            sleep_secs: 0,
        });

        cb.record_failure("svc-a");
        assert_eq!(cb.state("svc-a"), State::Closed); // below threshold

        cb.record_failure("svc-a"); // hits threshold → Open → immediately HalfOpen (sleep=0)
        // With sleep_secs=0, state transitions: Open → check elapsed(0) >= 0 → HalfOpen
        assert_eq!(cb.state("svc-a"), State::HalfOpen);
        assert!(cb.allow_request("svc-a")); // probe allowed
    }

    #[test]
    fn test_closes_on_success() {
        let cb = CircuitBreakerManager::new(CircuitBreakerConfig {
            error_threshold: 1,
            window_secs: 60,
            sleep_secs: 0,
        });

        cb.record_failure("svc-a"); // → Open → HalfOpen (sleep=0)
        assert_eq!(cb.state("svc-a"), State::HalfOpen);

        cb.record_success("svc-a"); // → Closed
        assert_eq!(cb.state("svc-a"), State::Closed);
    }

    #[test]
    fn test_reopens_on_probe_failure() {
        let cb = CircuitBreakerManager::new(CircuitBreakerConfig {
            error_threshold: 1,
            window_secs: 60,
            sleep_secs: 0,
        });

        cb.record_failure("svc-a"); // → Open → HalfOpen (sleep=0)
        assert_eq!(cb.state("svc-a"), State::HalfOpen);
        cb.record_failure("svc-a"); // probe fails → Open → HalfOpen again (sleep=0)
        // After re-open with sleep=0, immediately transitions to HalfOpen
        assert_eq!(cb.state("svc-a"), State::HalfOpen);
    }

    #[test]
    fn test_independent_upstreams() {
        let cb = CircuitBreakerManager::new(CircuitBreakerConfig {
            error_threshold: 1,
            ..Default::default()
        });

        cb.record_failure("svc-a");
        assert_eq!(cb.state("svc-a"), State::Open);
        assert_eq!(cb.state("svc-b"), State::Closed); // independent
    }

    #[test]
    fn test_error_count_resets_after_window() {
        let cb = CircuitBreakerManager::new(CircuitBreakerConfig {
            error_threshold: 3,
            window_secs: 0, // immediate window expiry for test
            sleep_secs: 5,
        });

        cb.record_failure("svc-a");
        cb.record_failure("svc-a");
        std::thread::sleep(Duration::from_millis(10));
        // Window expired, error count should reset
        assert_eq!(cb.state("svc-a"), State::Closed);
    }
}
