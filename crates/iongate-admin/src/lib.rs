//! # iongate-admin
//!
//! REST Admin API for managing gateway resources at runtime.
//!
//! ## Endpoints
//!
//! | Method | Path | Description |
//! |--------|------|-------------|
//! | GET    | /api/routes          | List all routes |
//! | GET    | /api/routes/:id      | Get route by ID |
//! | PUT    | /api/routes/:id      | Create/update route |
//! | DELETE | /api/routes/:id      | Delete route |
//! | GET    | /api/upstreams       | List all upstreams |
//! | PUT    | /api/upstreams/:name | Create/update upstream |
//! | GET    | /api/plugins         | List active plugins |
//! | GET    | /api/config          | Get current config |
//! | GET    | /api/status          | Gateway status + stats |

pub mod api;
pub mod handler;
