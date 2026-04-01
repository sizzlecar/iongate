//! # iongate-config
//!
//! Configuration management for iongate.
//! - YAML file loading
//! - Embedded KV store (redb) for Admin API persistence
//! - Hot reload notification

pub mod store;
pub mod loader;
pub mod hot_reload;
