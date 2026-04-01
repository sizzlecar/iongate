//! Protocol detection and handling — determines how to proxy a request
//! based on protocol type (HTTP, gRPC, WebSocket, SSE).
//!
//! Key behaviors per protocol:
//! - **HTTP**: Normal request/response, body may be buffered for plugins
//! - **gRPC**: HTTP/2, content-type: application/grpc, streaming, no body buffering
//! - **WebSocket**: HTTP/1.1 Upgrade, bidirectional, no body processing
//! - **SSE**: HTTP, text/event-stream, streaming response, no body buffering

use std::collections::HashMap;

/// Detected protocol type for a request
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Protocol {
    /// Standard HTTP request/response
    Http,
    /// gRPC over HTTP/2
    Grpc,
    /// WebSocket upgrade
    WebSocket,
    /// Server-Sent Events (streaming response)
    Sse,
}

impl Protocol {
    /// Whether response body should be buffered for plugin processing
    pub fn should_buffer_response(&self) -> bool {
        match self {
            Protocol::Http => true,
            Protocol::Grpc => false,   // streaming, don't buffer
            Protocol::WebSocket => false,
            Protocol::Sse => false,    // streaming
        }
    }

    /// Whether this is a streaming protocol (no content-length)
    pub fn is_streaming(&self) -> bool {
        matches!(self, Protocol::Grpc | Protocol::WebSocket | Protocol::Sse)
    }

    /// Whether this protocol requires HTTP/2
    pub fn requires_h2(&self) -> bool {
        matches!(self, Protocol::Grpc)
    }
}

/// Detect protocol from request headers
pub fn detect(headers: &HashMap<String, String>, http_version: Option<&str>) -> Protocol {
    // WebSocket: Upgrade header
    if let Some(upgrade) = headers.get("upgrade") {
        if upgrade.eq_ignore_ascii_case("websocket") {
            return Protocol::WebSocket;
        }
    }

    // gRPC: content-type starts with application/grpc
    if let Some(ct) = headers.get("content-type") {
        if ct.starts_with("application/grpc") {
            return Protocol::Grpc;
        }
    }

    // SSE: Accept: text/event-stream
    if let Some(accept) = headers.get("accept") {
        if accept.contains("text/event-stream") {
            return Protocol::Sse;
        }
    }

    Protocol::Http
}

/// Headers that must be preserved for WebSocket upgrade
pub const WEBSOCKET_HEADERS: &[&str] = &[
    "upgrade",
    "connection",
    "sec-websocket-key",
    "sec-websocket-version",
    "sec-websocket-protocol",
    "sec-websocket-extensions",
];

/// Headers that must be preserved for gRPC
pub const GRPC_HEADERS: &[&str] = &[
    "grpc-timeout",
    "grpc-encoding",
    "grpc-accept-encoding",
    "te", // must be "trailers" for gRPC
];

/// Generate WebSocket accept key from client key (for response validation)
pub fn websocket_accept_key(client_key: &str) -> String {
    let combined = format!("{}258EAFA5-E914-47DA-95CA-5AB5DC11505E", client_key);
    let hash = sha1_smol::Sha1::from(combined).digest().bytes();
    base64_encode(&hash)
}

fn base64_encode(data: &[u8]) -> String {
    use base64::prelude::*;
    BASE64_STANDARD.encode(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn test_detect_http() {
        let h = headers(&[("content-type", "application/json")]);
        assert_eq!(detect(&h, None), Protocol::Http);
    }

    #[test]
    fn test_detect_grpc() {
        let h = headers(&[("content-type", "application/grpc")]);
        assert_eq!(detect(&h, None), Protocol::Grpc);

        let h2 = headers(&[("content-type", "application/grpc+proto")]);
        assert_eq!(detect(&h2, None), Protocol::Grpc);
    }

    #[test]
    fn test_detect_websocket() {
        let h = headers(&[("upgrade", "websocket"), ("connection", "Upgrade")]);
        assert_eq!(detect(&h, None), Protocol::WebSocket);
    }

    #[test]
    fn test_detect_sse() {
        let h = headers(&[("accept", "text/event-stream")]);
        assert_eq!(detect(&h, None), Protocol::Sse);
    }

    #[test]
    fn test_buffer_decisions() {
        assert!(Protocol::Http.should_buffer_response());
        assert!(!Protocol::Grpc.should_buffer_response());
        assert!(!Protocol::WebSocket.should_buffer_response());
        assert!(!Protocol::Sse.should_buffer_response());
    }

    #[test]
    fn test_streaming() {
        assert!(!Protocol::Http.is_streaming());
        assert!(Protocol::Grpc.is_streaming());
        assert!(Protocol::WebSocket.is_streaming());
        assert!(Protocol::Sse.is_streaming());
    }

    #[test]
    fn test_h2_requirement() {
        assert!(Protocol::Grpc.requires_h2());
        assert!(!Protocol::Http.requires_h2());
        assert!(!Protocol::WebSocket.requires_h2());
    }

    #[test]
    fn test_websocket_accept_key() {
        let key = websocket_accept_key("dGhlIHNhbXBsZSBub25jZQ==");
        // Should produce a base64-encoded SHA-1 hash (28 chars)
        assert!(!key.is_empty());
        assert!(key.ends_with('='), "should be base64 padded: {}", key);
        // Deterministic: same input = same output
        let key2 = websocket_accept_key("dGhlIHNhbXBsZSBub25jZQ==");
        assert_eq!(key, key2);
    }
}
