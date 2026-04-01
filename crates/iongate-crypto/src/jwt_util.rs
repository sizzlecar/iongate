//! JWT HMAC-SHA256 verification — compatible with Java `JwtUtil`.
//!
//! Secret = `email + googleId + "quan"`.

use base64::prelude::*;
use serde::{Deserialize, Serialize};

use crate::aes_util::CryptoError;

// ---------------------------------------------------------------------------
// Claims
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Claims {
    pub id: Option<i64>,
    pub email: Option<String>,
    pub nick_name: Option<String>,
    pub country_code: Option<String>,
    pub device_id: Option<String>,
    pub google_id: Option<String>,
    pub current_time_millis: Option<i64>,
    pub exp: Option<i64>,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Pad Base64-URL encoded string to a multiple of 4.
fn pad_b64(s: &str) -> String {
    let rem = s.len() % 4;
    if rem == 0 {
        s.to_string()
    } else {
        format!("{}{}", s, "=".repeat(4 - rem))
    }
}

/// Build the HMAC-SHA256 secret from claims.
fn build_secret(email: &str, google_id: &str) -> String {
    format!("{email}{google_id}quan")
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Decode the JWT payload **without** signature verification.
pub fn decode_claim(token: &str) -> Result<Claims, CryptoError> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 {
        return Err(CryptoError("invalid JWT: expected 3 parts".into()));
    }
    let payload_b64 = pad_b64(parts[1]);
    let payload_bytes = BASE64_URL_SAFE
        .decode(&payload_b64)
        .map_err(|e| CryptoError(format!("base64url decode payload: {e}")))?;
    serde_json::from_slice::<Claims>(&payload_bytes)
        .map_err(|e| CryptoError(format!("deserialize claims: {e}")))
}

/// Verify a JWT token using HMAC-SHA256 with `email + googleId + "quan"`.
///
/// Returns the decoded [`Claims`] on success.
pub fn verify(token: &str) -> Result<Claims, CryptoError> {
    // First decode claims to extract secret components.
    let claims = decode_claim(token)?;

    let email = claims.email.as_deref().unwrap_or("");
    let google_id = claims.google_id.as_deref().unwrap_or("");
    let secret = build_secret(email, google_id);

    let validation = {
        let mut v = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::HS256);
        v.set_required_spec_claims::<String>(&[]);
        v
    };
    let key = jsonwebtoken::DecodingKey::from_secret(secret.as_bytes());

    // Re-decode with verification through jsonwebtoken crate.
    let token_data =
        jsonwebtoken::decode::<Claims>(token, &key, &validation)
            .map_err(|e| CryptoError(format!("JWT verification failed: {e}")))?;
    Ok(token_data.claims)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_claim_and_verify_via_jsonwebtoken() {
        // Build a proper token with jsonwebtoken crate.
        let claims = Claims {
            id: Some(1),
            email: Some("test@example.com".into()),
            nick_name: Some("tester".into()),
            country_code: Some("US".into()),
            device_id: Some("dev1".into()),
            google_id: Some("gid123".into()),
            current_time_millis: Some(1700000000000),
            exp: Some(4102444800),
        };

        let secret = "test@example.comgid123quan";
        let header = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256);
        let key = jsonwebtoken::EncodingKey::from_secret(secret.as_bytes());
        let token = jsonwebtoken::encode(&header, &claims, &key).unwrap();

        // decode_claim (no verification)
        let decoded = decode_claim(&token).unwrap();
        assert_eq!(decoded.id, Some(1));
        assert_eq!(decoded.email.as_deref(), Some("test@example.com"));
        assert_eq!(decoded.google_id.as_deref(), Some("gid123"));

        // verify (HMAC256)
        let verified = verify(&token).unwrap();
        assert_eq!(verified.id, Some(1));
        assert_eq!(verified.email.as_deref(), Some("test@example.com"));
    }

    #[test]
    fn verify_bad_signature_fails() {
        let claims = Claims {
            id: Some(2),
            email: Some("bad@example.com".into()),
            nick_name: None,
            country_code: None,
            device_id: None,
            google_id: Some("gid_wrong".into()),
            current_time_millis: None,
            exp: Some(4102444800),
        };

        // Sign with wrong secret.
        let header = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256);
        let key = jsonwebtoken::EncodingKey::from_secret(b"wrong_secret");
        let token = jsonwebtoken::encode(&header, &claims, &key).unwrap();

        // verify should fail because secret doesn't match email+googleId+"quan"
        let result = verify(&token);
        assert!(result.is_err());
    }

    #[test]
    fn invalid_token_format() {
        assert!(decode_claim("not.a.valid.jwt.token").is_err());
        assert!(decode_claim("onlytwoparts.here").is_err());
    }
}
