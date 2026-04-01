//! Gateway error types — the universal error that flows through the entire system.

use std::fmt;

/// A structured error that can be converted into an HTTP response.
/// Used by plugins to reject requests and by the engine to report errors.
#[derive(Debug, Clone, serde::Serialize)]
pub struct GatewayError {
    /// HTTP status code to return to the client
    #[serde(skip)]
    pub status: u16,
    /// Application-level error code (e.g., "-10003")
    pub code: String,
    /// Human-readable error message
    pub msg: String,
    /// Always null in error responses
    pub data: Option<serde_json::Value>,
}

impl GatewayError {
    pub fn new(status: u16, code: impl Into<String>, msg: impl Into<String>) -> Self {
        Self { status, code: code.into(), msg: msg.into(), data: None }
    }

    /// HTTP 200 with error in JSON body (Java gateway convention)
    pub fn business(code: impl Into<String>, msg: impl Into<String>) -> Self {
        Self::new(200, code, msg)
    }

    /// HTTP 403 Forbidden
    pub fn forbidden(code: impl Into<String>, msg: impl Into<String>) -> Self {
        Self::new(403, code, msg)
    }

    /// HTTP 502 Bad Gateway
    pub fn bad_gateway(msg: impl Into<String>) -> Self {
        Self::new(502, "-50008", msg)
    }

    /// Serialize to JSON response body
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| {
            format!(r#"{{"code":"{}","msg":"{}","data":null}}"#, self.code, self.msg)
        })
    }
}

impl fmt::Display for GatewayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}: {}", self.status, self.code, self.msg)
    }
}

impl std::error::Error for GatewayError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_json_format() {
        let err = GatewayError::business("-10003", "login expired");
        let json: serde_json::Value = serde_json::from_str(&err.to_json()).unwrap();
        assert_eq!(json["code"], "-10003");
        assert_eq!(json["msg"], "login expired");
        assert!(json["data"].is_null());
    }
}
