//! Spring Cloud Gateway configuration compatibility layer.
//!
//! Parses Spring Gateway YAML format and converts to iongate internal config.
//! This allows iongate to use the exact same Nacos config YAML as the Java gateway,
//! enabling zero-config migration.

pub mod parser;

pub use parser::SpringGatewayConfig;
