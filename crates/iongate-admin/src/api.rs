//! HTTP server for Admin API — runs on a separate port (default 9090).

use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tracing::{info, warn};

use iongate_config::store::Store;
use crate::handler;

/// Start the Admin API server
pub async fn serve(addr: &str, store: Arc<Store>) {
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) => {
            warn!("admin api bind failed on {}: {}", addr, e);
            return;
        }
    };
    info!(addr = addr, "admin api started");

    loop {
        if let Ok((mut stream, _)) = listener.accept().await {
            let store = store.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 65536];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                if n == 0 { return; }

                let request = String::from_utf8_lossy(&buf[..n]);
                let (method, path, body) = parse_request(&request);

                let (status, response_body) = handle_request(&method, &path, &body, &store);

                let response = format!(
                    "HTTP/1.1 {}\r\nContent-Type: application/json\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\n\r\n{}",
                    status, response_body.len(), response_body
                );
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    }
}

fn parse_request(raw: &str) -> (String, String, String) {
    let mut lines = raw.lines();
    let first_line = lines.next().unwrap_or("");
    let parts: Vec<&str> = first_line.split_whitespace().collect();

    let method = parts.first().unwrap_or(&"GET").to_string();
    let path = parts.get(1).unwrap_or(&"/").to_string();

    // Extract body (after empty line)
    let body = raw.split("\r\n\r\n").nth(1).unwrap_or("").to_string();

    (method, path, body)
}

fn handle_request(method: &str, path: &str, body: &str, store: &Store) -> (&'static str, String) {
    match (method, path) {
        // Routes
        ("GET", "/api/routes") => {
            let routes = handler::list_routes(store);
            ("200 OK", serde_json::to_string(&handler::ApiResponse::ok(routes)).unwrap())
        }
        ("GET", p) if p.starts_with("/api/routes/") => {
            let id = &p["/api/routes/".len()..];
            match handler::get_route(store, id) {
                Some(route) => ("200 OK", serde_json::to_string(&handler::ApiResponse::ok(route)).unwrap()),
                None => ("404 Not Found", serde_json::to_string(&handler::ApiResponse::<()>::error(404, "route not found")).unwrap()),
            }
        }
        ("PUT", p) if p.starts_with("/api/routes/") => {
            match serde_json::from_str::<handler::RouteResource>(body) {
                Ok(route) => {
                    match handler::put_route(store, &route) {
                        Ok(_) => ("200 OK", serde_json::to_string(&handler::ApiResponse::ok("created")).unwrap()),
                        Err(e) => ("500 Internal Server Error", serde_json::to_string(&handler::ApiResponse::<()>::error(500, e)).unwrap()),
                    }
                }
                Err(e) => ("400 Bad Request", serde_json::to_string(&handler::ApiResponse::<()>::error(400, format!("invalid json: {}", e))).unwrap()),
            }
        }
        ("DELETE", p) if p.starts_with("/api/routes/") => {
            let id = &p["/api/routes/".len()..];
            if handler::delete_route(store, id) {
                ("200 OK", serde_json::to_string(&handler::ApiResponse::ok("deleted")).unwrap())
            } else {
                ("404 Not Found", serde_json::to_string(&handler::ApiResponse::<()>::error(404, "not found")).unwrap())
            }
        }

        // Upstreams
        ("GET", "/api/upstreams") => {
            let upstreams = handler::list_upstreams(store);
            ("200 OK", serde_json::to_string(&handler::ApiResponse::ok(upstreams)).unwrap())
        }
        ("PUT", p) if p.starts_with("/api/upstreams/") => {
            match serde_json::from_str::<handler::UpstreamResource>(body) {
                Ok(upstream) => {
                    match handler::put_upstream(store, &upstream) {
                        Ok(_) => ("200 OK", serde_json::to_string(&handler::ApiResponse::ok("created")).unwrap()),
                        Err(e) => ("500 Internal Server Error", serde_json::to_string(&handler::ApiResponse::<()>::error(500, e)).unwrap()),
                    }
                }
                Err(e) => ("400 Bad Request", serde_json::to_string(&handler::ApiResponse::<()>::error(400, format!("invalid json: {}", e))).unwrap()),
            }
        }

        // Status
        ("GET", "/api/status") => {
            let status = handler::GatewayStatus {
                version: env!("CARGO_PKG_VERSION"),
                uptime_secs: 0, // TODO: track uptime
                route_count: handler::list_routes(store).len(),
                plugin_count: 0,
            };
            ("200 OK", serde_json::to_string(&handler::ApiResponse::ok(status)).unwrap())
        }

        // CORS preflight
        ("OPTIONS", _) => ("204 No Content", String::new()),

        _ => ("404 Not Found", serde_json::to_string(&handler::ApiResponse::<()>::error(404, "not found")).unwrap()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_request() {
        let raw = "GET /api/routes HTTP/1.1\r\nHost: localhost\r\n\r\n";
        let (method, path, body) = parse_request(raw);
        assert_eq!(method, "GET");
        assert_eq!(path, "/api/routes");
        assert!(body.is_empty());
    }

    #[test]
    fn test_parse_request_with_body() {
        let raw = "PUT /api/routes/test HTTP/1.1\r\nContent-Type: application/json\r\n\r\n{\"id\":\"test\"}";
        let (method, path, body) = parse_request(raw);
        assert_eq!(method, "PUT");
        assert_eq!(path, "/api/routes/test");
        assert_eq!(body, "{\"id\":\"test\"}");
    }

    #[test]
    fn test_handle_routes_crud() {
        let store = Store::in_memory().unwrap();

        // List empty
        let (status, body) = handle_request("GET", "/api/routes", "", &store);
        assert_eq!(status, "200 OK");
        assert!(body.contains("[]"));

        // Create
        let route_json = r#"{"id":"test","paths":["/api/test/**"],"upstream":"test-svc","plugins":[],"priority":0,"metadata":null}"#;
        let (status, _) = handle_request("PUT", "/api/routes/test", route_json, &store);
        assert_eq!(status, "200 OK");

        // Get
        let (status, body) = handle_request("GET", "/api/routes/test", "", &store);
        assert_eq!(status, "200 OK");
        assert!(body.contains("test-svc"));

        // List
        let (_, body) = handle_request("GET", "/api/routes", "", &store);
        assert!(body.contains("test-svc"));

        // Delete
        let (status, _) = handle_request("DELETE", "/api/routes/test", "", &store);
        assert_eq!(status, "200 OK");

        // Get deleted
        let (status, _) = handle_request("GET", "/api/routes/test", "", &store);
        assert_eq!(status, "404 Not Found");
    }

    #[test]
    fn test_handle_status() {
        let store = Store::in_memory().unwrap();
        let (status, body) = handle_request("GET", "/api/status", "", &store);
        assert_eq!(status, "200 OK");
        assert!(body.contains("version"));
    }

    #[test]
    fn test_handle_404() {
        let store = Store::in_memory().unwrap();
        let (status, _) = handle_request("GET", "/api/unknown", "", &store);
        assert_eq!(status, "404 Not Found");
    }
}
