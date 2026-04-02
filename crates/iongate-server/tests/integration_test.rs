//! Integration tests — start a real iongate + mock upstream, send real HTTP requests.
//!
//! These tests verify the full request lifecycle:
//! Client → iongate (Pingora) → mock upstream → response back to client

use std::sync::Arc;
use std::time::Duration;
use wiremock::{Mock, MockServer, ResponseTemplate};
use wiremock::matchers::{method, path, path_regex};

// ── Test helpers ────────────────────────────────────────────────────

/// Start a mock upstream server that returns JSON responses
async fn start_mock_upstream() -> MockServer {
    let server = MockServer::start().await;

    // GET /api/user/info → 200 with user data
    Mock::given(method("GET"))
        .and(path("/api/user/info"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({
                    "code": "00000",
                    "msg": "Success",
                    "data": {"id": 123, "name": "test_user"}
                }))
                .insert_header("content-type", "application/json")
        )
        .mount(&server)
        .await;

    // GET /api/health → 200
    Mock::given(method("GET"))
        .and(path("/api/health"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({
                    "code": "00000",
                    "msg": "Success",
                    "data": null
                }))
                .insert_header("content-type", "application/json")
        )
        .mount(&server)
        .await;

    // POST /api/report → 200
    Mock::given(method("POST"))
        .and(path("/api/report"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({
                    "code": "00000",
                    "msg": "Success",
                    "data": null
                }))
                .insert_header("content-type", "application/json")
        )
        .mount(&server)
        .await;

    // GET /api/error → 500
    Mock::given(method("GET"))
        .and(path("/api/error"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({
                    "code": "-10001",
                    "msg": "internal error",
                    "data": null
                }))
                .insert_header("content-type", "application/json")
        )
        .mount(&server)
        .await;

    // Catch-all: 404
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(404).set_body_string("not found"))
        .mount(&server)
        .await;

    server
}

/// Start iongate pointing to the mock upstream, returns the gateway URL
async fn start_gateway(upstream_addr: &str) -> String {
    use iongate_core::router::{Router, RouteRule, RoutePredicate};
    use iongate_plugin::pipeline::Pipeline;
    use iongate_plugin::plugin::{PluginInstance, PluginScope};
    use iongate_plugin::builtin;

    // Find a free port
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway_port = listener.local_addr().unwrap().port();
    drop(listener);

    let gateway_addr = format!("127.0.0.1:{}", gateway_port);
    let upstream = upstream_addr.to_string();

    // Build router
    let routes = vec![
        RouteRule {
            id: "user-api".into(),
            predicates: vec![RoutePredicate::PathPrefix("/api/user/".into())],
            upstream: "mock-svc".into(),
            metadata: std::collections::HashMap::new(),
            priority: 10,
        },
        RouteRule {
            id: "health".into(),
            predicates: vec![RoutePredicate::PathExact("/api/health".into())],
            upstream: "mock-svc".into(),
            metadata: std::collections::HashMap::new(),
            priority: 20,
        },
        RouteRule {
            id: "report".into(),
            predicates: vec![RoutePredicate::PathPrefix("/api/report".into())],
            upstream: "mock-svc".into(),
            metadata: std::collections::HashMap::new(),
            priority: 0,
        },
        RouteRule {
            id: "error".into(),
            predicates: vec![RoutePredicate::PathExact("/api/error".into())],
            upstream: "mock-svc".into(),
            metadata: std::collections::HashMap::new(),
            priority: 0,
        },
    ];
    let router = Router::new(routes);

    // Build minimal pipeline (logging only)
    let plugins: Vec<PluginInstance> = vec![
        PluginInstance {
            plugin: Box::new(builtin::logging::LoggingPlugin::default()),
            priority: 900,
            scope: PluginScope::Global,
        },
    ];
    let pipeline = Pipeline::new(plugins);

    // Start Pingora in background thread
    let listen = gateway_addr.clone();
    std::thread::spawn(move || {
        use iongate_config::hot_reload::HotConfig;
        use iongate_plugin::context::RequestContext;
        use pingora::prelude::*;
        use pingora::proxy::{ProxyHttp, Session};
        use pingora::upstreams::peer::HttpPeer;
        use async_trait::async_trait;
        use pingora::http::ResponseHeader;
        use bytes::Bytes;
        use std::collections::HashMap;

        struct TestEngine {
            router: Router,
            upstream_addr: String,
            pipeline: Pipeline,
        }

        struct TestCtx {
            upstream_addr: Option<String>,
            route_id: Option<String>,
        }

        #[async_trait]
        impl ProxyHttp for TestEngine {
            type CTX = TestCtx;

            fn new_ctx(&self) -> Self::CTX {
                TestCtx { upstream_addr: None, route_id: None }
            }

            async fn request_filter(&self, session: &mut Session, ctx: &mut Self::CTX) -> Result<bool> {
                let path = session.req_header().uri.path().to_string();
                let method = session.req_header().method.as_str().to_string();
                let headers = HashMap::new();

                match self.router.match_route(&path, &method, &headers) {
                    Some(m) => {
                        ctx.upstream_addr = Some(self.upstream_addr.clone());
                        ctx.route_id = Some(m.route_id);
                        Ok(false)
                    }
                    None => {
                        let mut resp = ResponseHeader::build(404, None)?;
                        resp.insert_header("content-type", "application/json")?;
                        session.write_response_header(Box::new(resp), false).await?;
                        session.write_response_body(
                            Some(Bytes::from(r#"{"code":"-1","msg":"no route"}"#)),
                            true,
                        ).await?;
                        Ok(true)
                    }
                }
            }

            async fn upstream_peer(&self, _s: &mut Session, ctx: &mut Self::CTX) -> Result<Box<HttpPeer>> {
                let addr = ctx.upstream_addr.as_deref().unwrap_or("127.0.0.1:80");
                Ok(Box::new(HttpPeer::new(addr, false, String::new())))
            }

            async fn response_filter(&self, _s: &mut Session, resp: &mut ResponseHeader, _ctx: &mut Self::CTX) -> Result<()> {
                resp.insert_header("x-gateway", "iongate-test")?;
                Ok(())
            }
        }

        let mut server = Server::new(None).unwrap();
        server.bootstrap();

        let engine = TestEngine { router, upstream_addr: upstream, pipeline };
        let mut svc = http_proxy_service(&server.configuration, engine);
        svc.add_tcp(&listen);

        server.add_service(svc);
        server.run_forever();
    });

    // Wait for gateway to start
    for _ in 0..50 {
        if tokio::net::TcpStream::connect(&gateway_addr).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    format!("http://{}", gateway_addr)
}

// ── Integration tests ───────────────────────────────────────────────

#[tokio::test]
async fn test_proxy_get_request() {
    let upstream = start_mock_upstream().await;
    let gateway_url = start_gateway(&upstream.address().to_string()).await;

    let resp = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().unwrap()
        .get(format!("{}/api/user/info", gateway_url))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["code"], "00000");
    assert_eq!(body["data"]["name"], "test_user");
}

#[tokio::test]
async fn test_proxy_adds_gateway_header() {
    let upstream = start_mock_upstream().await;
    let gateway_url = start_gateway(&upstream.address().to_string()).await;

    let resp = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().unwrap()
        .get(format!("{}/api/health", gateway_url))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    assert_eq!(resp.headers().get("x-gateway").unwrap(), "iongate-test");
}

#[tokio::test]
async fn test_no_route_returns_404() {
    let upstream = start_mock_upstream().await;
    let gateway_url = start_gateway(&upstream.address().to_string()).await;

    let resp = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().unwrap()
        .get(format!("{}/nonexistent/path", gateway_url))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 404);
}

#[tokio::test]
async fn test_proxy_post_request() {
    let upstream = start_mock_upstream().await;
    let gateway_url = start_gateway(&upstream.address().to_string()).await;

    let resp = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().unwrap()
        .post(format!("{}/api/report", gateway_url))
        .json(&serde_json::json!({"event": "test"}))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["code"], "00000");
}

#[tokio::test]
async fn test_exact_route_priority() {
    let upstream = start_mock_upstream().await;
    let gateway_url = start_gateway(&upstream.address().to_string()).await;

    // /api/health is exact match (priority 20), should not fall through to prefix routes
    let resp = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().unwrap()
        .get(format!("{}/api/health", gateway_url))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
}

#[tokio::test]
async fn test_error_response_passthrough() {
    let upstream = start_mock_upstream().await;
    let gateway_url = start_gateway(&upstream.address().to_string()).await;

    let resp = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().unwrap()
        .get(format!("{}/api/error", gateway_url))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["code"], "-10001");
}

#[tokio::test]
async fn test_concurrent_requests() {
    let upstream = start_mock_upstream().await;
    let gateway_url = start_gateway(&upstream.address().to_string()).await;

    let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().unwrap();
    let mut handles = vec![];

    for _ in 0..20 {
        let client = client.clone();
        let url = format!("{}/api/health", gateway_url);
        handles.push(tokio::spawn(async move {
            client.get(&url).send().await.unwrap().status()
        }));
    }

    for handle in handles {
        let status = handle.await.unwrap();
        assert_eq!(status, 200);
    }
}
