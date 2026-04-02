# iongate

A high-performance, plugin-driven API gateway built on Rust and [Pingora](https://github.com/cloudflare/pingora).

**Rust-level performance × Dynamic configuration × Pluggable architecture × Zero external dependencies**

## Why iongate

| | Spring Cloud Gateway | iongate |
|---|---|---|
| Memory | 300–800 MB | **25 MB** |
| Startup | 5–15 seconds | **< 1 second** |
| Binary | ~200 MB (JRE + JAR) | **9.5 MB** |
| GC pauses | Yes (causes P99 jitter) | **None** |
| Config reload | Requires restart | **Hot-reload (milliseconds)** |

## Features

- **6-phase plugin pipeline**: Access → PreRoute → PreProxy → PostProxy → Response → Log
- **14 built-in plugins**: Auth, rate limiting, CORS, IP restrict, circuit breaker, and more
- **Multi-protocol**: HTTP/1.1, HTTP/2, gRPC, WebSocket, SSE
- **Dynamic config**: Nacos integration with long-polling hot-reload
- **Spring Gateway compatible**: Read your existing Spring Cloud Gateway YAML config directly
- **Prometheus metrics**: `/metrics` endpoint for monitoring
- **Admin API**: REST API for runtime route/upstream management
- **Distributed rate limiting**: Redis-backed sliding window counter
- **Circuit breaker**: Per-upstream, 3-state (Closed/Open/HalfOpen)
- **TLS termination**: SNI routing with wildcard certificate support

## Quick Start

```bash
# Build
cargo build --release -p iongate-server

# Run with a config file
./target/release/iongate config.yaml

# Or with environment variables
NACOS_SERVER_ADDR=http://nacos:8848 \
NACOS_NAMESPACE=prod \
REDIS_URL=redis://redis:6379 \
./target/release/iongate gateway-config.yaml
```

## Configuration

iongate reads Spring Cloud Gateway YAML format natively:

```yaml
spring:
  cloud:
    gateway:
      routes:
        - id: user-api
          uri: lb://user-service
          predicates:
            - Path=/api/user/**
          filters:
            - name: Authenticate
              args:
                type: must_auth

        - id: public-api
          uri: lb://public-service
          predicates:
            - Path=/api/public/**
          filters:
            - name: Authenticate
              args:
                type: no_auth

safety:
  sign:
    whiteList: ["/api/health"]
    expireMinutes: 5

encrypt:
  whiteList: ["/api/health"]
  profile: prod

ignored:
  auth:
    urls: ["/api/health", "/api/login"]
```

## Architecture

```
┌─────────────────────────────────────────────────────┐
│                 iongate-server                       │
│  Assembler: loads config, builds pipeline, starts    │
└────────┬──────────────┬────────────────┬────────────┘
         │              │                │
┌────────▼────┐  ┌──────▼─────────┐  ┌───▼──────────┐
│ iongate-core│  │ iongate-plugin │  │iongate-crypto│
│ Router, LB  │  │ Pipeline,      │  │ AES, RSA,    │
│ Health, CB  │  │ Builtin plugins│  │ JWT, Sign    │
│ Protocol    │  │ WASM (planned) │  │              │
└─────────────┘  └────────────────┘  └──────────────┘
         │              │
┌────────▼────┐  ┌──────▼─────────┐
│iongate-conf │  │ iongate-admin  │
│ YAML, redb  │  │ REST API       │
│ Hot-reload  │  │ CRUD           │
└─────────────┘  └────────────────┘
```

## Endpoints

| Port | Path | Description |
|------|------|-------------|
| 8080 | `/*` | Proxy traffic |
| 8090 | `/health` | Health check (K8s probe) |
| 8090 | `/metrics` | Prometheus metrics |
| 9090 | `/api/*` | Admin API |

## Environment Variables

| Variable | Default | Description |
|----------|---------|-------------|
| `LISTEN_ADDR` | `0.0.0.0:8080` | Proxy listen address |
| `METRICS_ADDR` | `0.0.0.0:8090` | Metrics/health listen address |
| `NACOS_SERVER_ADDR` | `http://localhost:8848` | Nacos server address |
| `NACOS_NAMESPACE` | `test` | Nacos namespace |
| `REDIS_URL` | `redis://localhost:6379` | Redis connection URL |
| `PROFILE` | `test` | Environment profile (test skips encryption) |
| `GEOIP_PATH` | - | Path to MaxMind GeoLite2-Country.mmdb |
| `STATIC_UPSTREAMS` | - | Override upstreams: `svc1=host:port,svc2=host:port` |

## Plugin System

Every feature is a plugin. The core engine knows nothing about auth, signing, or encryption.

```rust
#[async_trait]
impl Plugin for MyPlugin {
    fn name(&self) -> &'static str { "my_plugin" }

    async fn on_access(&self, ctx: &mut RequestContext) -> Result<Action, GatewayError> {
        // Your logic here
        Ok(Action::Continue)
    }
}
```

Plugins communicate through a type-safe context:

```rust
// Plugin A sets a value
ctx.set::<String>("user_id", "12345".into());

// Plugin B reads it
let user_id = ctx.get::<String>("user_id");
```

## License

Apache-2.0
