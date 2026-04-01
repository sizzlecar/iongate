//! Hot reload — lock-free config swapping for zero-downtime updates.
//!
//! Uses arc-swap for atomic pointer swap: readers never block,
//! writers swap the entire config atomically.
//! Admin API writes to Store → builds new config → swaps pointer.

use arc_swap::ArcSwap;
use std::sync::Arc;
use tokio::sync::watch;
use tracing::info;

/// A hot-reloadable config holder.
///
/// Readers call `load()` to get the current config (lock-free, zero-copy Arc clone).
/// Writers call `update()` to atomically swap in a new config.
/// Watchers subscribe to change notifications via `subscribe()`.
pub struct HotConfig<T> {
    inner: ArcSwap<T>,
    notify_tx: watch::Sender<u64>,
    version: std::sync::atomic::AtomicU64,
}

impl<T> HotConfig<T> {
    pub fn new(initial: T) -> Self {
        let (tx, _) = watch::channel(0);
        Self {
            inner: ArcSwap::from_pointee(initial),
            notify_tx: tx,
            version: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// Get the current config (lock-free)
    pub fn load(&self) -> Arc<T> {
        self.inner.load_full()
    }

    /// Atomically swap in a new config and notify all watchers
    pub fn update(&self, new_config: T) {
        let version = self.version.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        self.inner.store(Arc::new(new_config));
        let _ = self.notify_tx.send(version);
        info!(version = version, "config hot-reloaded");
    }

    /// Get current config version
    pub fn version(&self) -> u64 {
        self.version.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Subscribe to config change notifications.
    /// Returns a receiver that yields the new version number on each update.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.notify_tx.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, PartialEq)]
    struct TestConfig {
        value: String,
    }

    #[test]
    fn test_load_initial() {
        let hot = HotConfig::new(TestConfig { value: "v1".into() });
        assert_eq!(hot.load().value, "v1");
        assert_eq!(hot.version(), 0);
    }

    #[test]
    fn test_update() {
        let hot = HotConfig::new(TestConfig { value: "v1".into() });
        hot.update(TestConfig { value: "v2".into() });
        assert_eq!(hot.load().value, "v2");
        assert_eq!(hot.version(), 1);
    }

    #[tokio::test]
    async fn test_watch_notification() {
        let hot = HotConfig::new(TestConfig { value: "v1".into() });
        let mut rx = hot.subscribe();

        hot.update(TestConfig { value: "v2".into() });

        // Receiver should see the new version
        rx.changed().await.unwrap();
        assert_eq!(*rx.borrow(), 1);
    }

    #[test]
    fn test_multiple_updates() {
        let hot = HotConfig::new(TestConfig { value: "v1".into() });
        for i in 1..=100 {
            hot.update(TestConfig { value: format!("v{}", i) });
        }
        assert_eq!(hot.load().value, "v100");
        assert_eq!(hot.version(), 100);
    }

    #[test]
    fn test_concurrent_reads() {
        let hot = Arc::new(HotConfig::new(TestConfig { value: "v1".into() }));
        let handles: Vec<_> = (0..10)
            .map(|_| {
                let hot = hot.clone();
                std::thread::spawn(move || {
                    for _ in 0..1000 {
                        let _ = hot.load();
                    }
                })
            })
            .collect();

        hot.update(TestConfig { value: "v2".into() });

        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(hot.load().value, "v2");
    }
}
