//! # iongate-core
//!
//! Core proxy engine for iongate. Handles routing, upstream management,
//! health checking, and the Pingora adapter layer.
//!
//! This crate knows nothing about plugins, auth, signing, or any business logic.
//! It provides the raw proxy machinery that other crates build upon.

pub mod router;
pub mod upstream;
pub mod health;
pub mod engine;
pub mod error;
pub mod circuit_breaker;
pub mod retry;
pub mod protocol;
pub mod tls;
