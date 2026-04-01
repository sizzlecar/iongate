//! # iongate-plugin
//!
//! Plugin system for iongate. Defines the 6-phase plugin lifecycle,
//! pipeline orchestration, WASM sandbox runtime, and builtin plugins.
//!
//! ## 6-Phase Request Lifecycle
//!
//! ```text
//! Client Request
//!     │
//!     ▼
//! ┌──────────┐
//! │  Access   │  Phase 1: Auth, IP blacklist, rate limit
//! └────┬─────┘
//!      ▼
//! ┌──────────┐
//! │ PreRoute  │  Phase 2: Header injection, request rewrite
//! └────┬─────┘
//!      ▼
//! ┌──────────┐
//! │  Route    │  (handled by iongate-core router, not a plugin phase)
//! └────┬─────┘
//!      ▼
//! ┌──────────┐
//! │ PreProxy  │  Phase 3: Sign verification, circuit breaker, cache check
//! └────┬─────┘
//!      ▼
//! ┌──────────┐
//! │  Proxy    │  (handled by Pingora engine)
//! └────┬─────┘
//!      ▼
//! ┌──────────┐
//! │ PostProxy │  Phase 4: Response header modification
//! └────┬─────┘
//!      ▼
//! ┌──────────┐
//! │ Response  │  Phase 5: Response body rewrite (i18n, encryption)
//! └────┬─────┘
//!      ▼
//! ┌──────────┐
//! │   Log     │  Phase 6: Access logging, metrics emission
//! └────┬─────┘
//!      ▼
//! Client Response
//! ```

pub mod plugin;
pub mod context;
pub mod pipeline;
pub mod wasm;
pub mod builtin;
