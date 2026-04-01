//! Nacos integration — service discovery + config hot-reload.

pub mod discovery;
pub mod config_listener;

pub use discovery::{NacosDiscovery, NacosConfig};
pub use config_listener::NacosConfigListener;
