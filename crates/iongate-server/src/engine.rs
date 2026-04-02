//! Pingora adapter — the anti-corruption boundary.
//!
//! Pure glue code. No business logic. Only knows about:
//! - Pingora's ProxyHttp trait
//! - iongate's Router, Pipeline, NacosDiscovery
//!
//! All business decisions happen inside plugins.

use async_trait::async_trait;
use bytes::Bytes;
use pingora::http::ResponseHeader;
use pingora::prelude::*;
use pingora::proxy::{ProxyHttp, Session};
use pingora::upstreams::peer::HttpPeer;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use iongate_observability::{access_log, metrics};

use crate::app_plugins::nacos::NacosDiscovery;
use crate::app_plugins::spring_compat::parser::SpringGatewayConfig;
use iongate_config::hot_reload::HotConfig;
use iongate_core::router::Router;
use iongate_plugin::context::RequestContext;
use iongate_plugin::pipeline::Pipeline;

/// Per-request state
pub struct EngineCtx {
    pub plugin_ctx: RequestContext,
    pub upstream_addr: Option<String>,
    pub response_buf: Vec<u8>,
    pub buffer_response: bool,
    pub response_complete: bool,
    /// Request timer for metrics
    pub request_start: Instant,
    /// Response status code (captured in response_filter)
    pub response_status: u16,
}

/// The gateway engine
pub struct GatewayEngine {
    router: Router,
    nacos: Option<Arc<NacosDiscovery>>,
    pipeline: Pipeline,
    #[allow(dead_code)]
    config: Arc<HotConfig<SpringGatewayConfig>>,
    /// Static upstream overrides (service_name -> addr), for local testing
    static_upstreams: HashMap<String, String>,
}

impl GatewayEngine {
    pub fn new(
        router: Router,
        nacos: Option<Arc<NacosDiscovery>>,
        pipeline: Pipeline,
        config: Arc<HotConfig<SpringGatewayConfig>>,
    ) -> Self {
        // Parse STATIC_UPSTREAMS env: "svc1=host:port,svc2=host:port"
        let static_upstreams = std::env::var("STATIC_UPSTREAMS")
            .unwrap_or_default()
            .split(',')
            .filter_map(|s| s.split_once('='))
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect();

        Self { router, nacos, pipeline, config, static_upstreams }
    }

    /// Resolve upstream: static override → Nacos → None
    async fn resolve_upstream(&self, service_name: &str) -> Option<String> {
        // 1. Static override (for local testing)
        if let Some(addr) = self.static_upstreams.get(service_name) {
            return Some(addr.clone());
        }
        // 2. Nacos discovery
        if let Some(ref nacos) = self.nacos {
            if let Some(addr) = nacos.select_instance(service_name).await {
                return Some(addr);
            }
        }
        None
    }
}

#[async_trait]
impl ProxyHttp for GatewayEngine {
    type CTX = EngineCtx;

    fn new_ctx(&self) -> Self::CTX {
        metrics::connection_opened();
        EngineCtx {
            plugin_ctx: RequestContext::new(String::new(), String::new(), None),
            upstream_addr: None,
            response_buf: Vec::new(),
            buffer_response: true,
            response_complete: false,
            request_start: Instant::now(),
            response_status: 0,
        }
    }

    async fn request_filter(
        &self,
        session: &mut Session,
        ctx: &mut Self::CTX,
    ) -> Result<bool> {
        let path = session.req_header().uri.path().to_string();
        let method = session.req_header().method.as_str().to_string();
        let query = session.req_header().uri.query().map(|q| q.to_string());

        // Extract request headers
        let mut headers = HashMap::new();
        for (name, value) in session.req_header().headers.iter() {
            if let Ok(v) = value.to_str() {
                headers.insert(name.as_str().to_lowercase(), v.to_string());
            }
        }

        ctx.plugin_ctx = RequestContext::new(path.clone(), method.clone(), query);
        ctx.plugin_ctx.request_headers = headers.clone();

        // Detect protocol — gRPC/WebSocket/SSE skip response body buffering
        let protocol = iongate_core::protocol::detect(&headers, None);
        ctx.buffer_response = protocol.should_buffer_response();
        ctx.plugin_ctx.streaming = protocol.is_streaming();
        ctx.plugin_ctx.set::<String>("protocol", format!("{:?}", protocol));

        // Plugin Phase 1: Access
        if let Err(e) = self.pipeline.run_access(&mut ctx.plugin_ctx).await {
            return self.send_error(session, e.status, &e.to_json()).await;
        }
        if ctx.plugin_ctx.response_sent {
            return self.send_error(session, 200, "").await;
        }

        // Plugin Phase 2: Pre-Route
        if let Err(e) = self.pipeline.run_pre_route(&mut ctx.plugin_ctx).await {
            return self.send_error(session, e.status, &e.to_json()).await;
        }

        // Route matching
        match self.router.match_route(&path, &method, &headers) {
            Some(route_match) => {
                ctx.plugin_ctx.route_id = Some(route_match.route_id);
                ctx.plugin_ctx.upstream = Some(route_match.upstream.clone());
                ctx.plugin_ctx.route_metadata = route_match.metadata;

                // Resolve upstream via Nacos
                match self.resolve_upstream(&route_match.upstream).await {
                    Some(addr) => ctx.upstream_addr = Some(addr),
                    None => {
                        let msg = format!(r#"{{"code":"-1","msg":"no upstream for {}","data":null}}"#, route_match.upstream);
                        return self.send_error(session, 502, &msg).await;
                    }
                }
            }
            None => {
                return self.send_error(session, 404, r#"{"code":"-1","msg":"no route matched","data":null}"#).await;
            }
        }

        // Plugin Phase 3: Pre-Proxy (sign verification, body reading)
        let mut body = ctx.plugin_ctx.request_body.take();
        if let Err(e) = self.pipeline.run_pre_proxy(&mut ctx.plugin_ctx, &mut body).await {
            return self.send_error(session, e.status, &e.to_json()).await;
        }
        ctx.plugin_ctx.request_body = body;

        Ok(false) // continue to upstream
    }

    async fn upstream_peer(
        &self,
        _session: &mut Session,
        ctx: &mut Self::CTX,
    ) -> Result<Box<HttpPeer>> {
        let addr = ctx.upstream_addr.as_deref().unwrap_or("127.0.0.1:80");
        let protocol_str = ctx.plugin_ctx.get::<String>("protocol").cloned().unwrap_or_default();
        let use_tls = false; // TODO: TLS support
        let mut peer = HttpPeer::new(addr, use_tls, String::new());

        // gRPC requires HTTP/2 to upstream
        if protocol_str == "Grpc" {
            peer.options.set_http_version(2, 2);
        }

        Ok(Box::new(peer))
    }

    async fn upstream_request_filter(
        &self,
        _session: &mut Session,
        upstream_request: &mut RequestHeader,
        ctx: &mut Self::CTX,
    ) -> Result<()> {
        // Inject plugin-modified headers to upstream
        let headers: Vec<(String, String)> = ctx.plugin_ctx.request_headers
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (key, value) in headers {
            let _ = upstream_request.insert_header(key, &value);
        }
        Ok(())
    }

    async fn response_filter(
        &self,
        _session: &mut Session,
        upstream_response: &mut ResponseHeader,
        ctx: &mut Self::CTX,
    ) -> Result<()> {
        // Standard response headers
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        upstream_response.insert_header("currentTime", &now_ms.to_string())?;
        upstream_response.insert_header("access-control-allow-origin", "*")?;

        // Capture status for metrics
        let status = upstream_response.status.as_u16();
        ctx.response_status = status;

        // Plugin Phase 4: Post-Proxy
        let mut plugin_headers = HashMap::new();
        let _ = self.pipeline.run_post_proxy(
            &mut ctx.plugin_ctx, status, &mut plugin_headers,
        ).await;

        // Check content type — only buffer JSON responses for i18n/encrypt
        let is_json = upstream_response.headers.get("content-type")
            .and_then(|v| v.to_str().ok())
            .map_or(false, |ct| ct.contains("application/json"));
        ctx.buffer_response = is_json;

        // Plugin response headers
        let resp_headers: Vec<(String, String)> = ctx.plugin_ctx.response_headers
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (key, value) in resp_headers {
            upstream_response.insert_header(key, &value)?;
        }

        // Remove content-length if we're going to modify the body
        if ctx.buffer_response {
            upstream_response.remove_header("content-length");
        }

        Ok(())
    }

    fn response_body_filter(
        &self,
        _session: &mut Session,
        body: &mut Option<Bytes>,
        end_of_stream: bool,
        ctx: &mut Self::CTX,
    ) -> Result<Option<std::time::Duration>> {
        if !ctx.buffer_response {
            // Streaming response — run chunk through plugins if streaming is enabled
            if ctx.plugin_ctx.streaming {
                if let Some(ref data) = body {
                    if ctx.plugin_ctx.stream_start.is_none() {
                        ctx.plugin_ctx.stream_start = Some(Instant::now());
                    }
                    let chunk = data.to_vec();
                    let result = tokio::task::block_in_place(|| {
                        tokio::runtime::Handle::current().block_on(async {
                            self.pipeline.run_response_chunk(
                                &mut ctx.plugin_ctx, &chunk, end_of_stream,
                            ).await
                        })
                    });
                    match result {
                        Ok(Some(modified)) => *body = Some(Bytes::from(modified)),
                        Ok(None) => *body = None, // chunk swallowed
                        Err(_) => {} // error: let chunk pass through
                    }
                }
            }
            // Non-streaming non-JSON: pass through without buffering
            return Ok(None);
        }

        // Accumulate body chunks
        if let Some(data) = body.take() {
            ctx.response_buf.extend_from_slice(&data);
        }

        if end_of_stream {
            // All chunks received — run response plugins
            // Use block_in_place to allow blocking in async context
            let buf = std::mem::take(&mut ctx.response_buf);
            let processed = tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(async {
                    self.pipeline.run_response(&mut ctx.plugin_ctx, buf).await
                        .unwrap_or_default()
                })
            });

            *body = Some(Bytes::from(processed));
            ctx.response_complete = true;

            // Record metrics
            let route = ctx.plugin_ctx.route_id.as_deref().unwrap_or("-");
            let duration = ctx.request_start.elapsed().as_secs_f64();
            metrics::record_request(route, &ctx.plugin_ctx.method, ctx.response_status, duration);
            metrics::connection_closed();

            // Log phase
            tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(async {
                    self.pipeline.run_log(&ctx.plugin_ctx).await;
                });
            });
        } else {
            // Not end of stream yet — suppress output until we have everything
            *body = None;
        }

        Ok(None)
    }
}

impl GatewayEngine {
    async fn send_error(&self, session: &mut Session, status: u16, body: &str) -> Result<bool> {
        let body_bytes = body.as_bytes();
        let mut resp = ResponseHeader::build(status, None)?;
        resp.insert_header("content-type", "application/json;charset=UTF-8")?;
        resp.insert_header("content-length", &body_bytes.len().to_string())?;
        resp.insert_header("access-control-allow-origin", "*")?;
        session.write_response_header(Box::new(resp), false).await?;
        if !body.is_empty() {
            session.write_response_body(Some(Bytes::from(body.to_string())), true).await?;
        }
        Ok(true)
    }
}
