//! Request signature verification pipeline.
//!
//! Flow: RSA-decrypt AES key -> sort JSON -> URL-encode -> append timestamp
//! -> AES encrypt -> Base64 -> MD5 -> compare with provided signature.

use crate::aes_util;
use crate::json_sort;
use crate::rsa_util;

use crate::aes_util::CryptoError;

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Verify a request signature.
///
/// # Arguments
/// * `body_json` — The JSON body (or sorted query-string JSON for GET).
/// * `encrypted_aes_key` — Base64-encoded RSA-encrypted AES key.
/// * `sign` — The expected MD5 signature.
/// * `timestamp` — Timestamp string to append before AES encryption.
/// * `private_key_pem` — RSA private key in PKCS#8 PEM format.
///
/// Returns `Ok(true)` if the signature matches, `Ok(false)` otherwise.
pub fn verify_sign(
    body_json: &str,
    encrypted_aes_key: &str,
    sign: &str,
    timestamp: &str,
    private_key_pem: &str,
) -> Result<bool, CryptoError> {
    // 1. RSA decrypt the AES key.
    let aes_key = rsa_util::decrypt_aes_key(encrypted_aes_key, &private_key_pem)?;

    // 2. Sort JSON keys and URL-encode the concatenated values.
    let sorted_encoded = json_sort::sort_value_and_encode(body_json)
        .map_err(|e| CryptoError(format!("json sort: {e}")))?;

    // 3. Append timestamp.
    let plaintext = format!("{sorted_encoded}{timestamp}");

    // 4. AES encrypt -> Base64.
    let encrypted_b64 = aes_util::encrypt(&plaintext, &aes_key)?;

    // 5. MD5.
    let digest = md5::compute(encrypted_b64.as_bytes());
    let computed_sign = format!("{:x}", digest);

    // 6. Compare (case-insensitive).
    Ok(computed_sign.eq_ignore_ascii_case(sign))
}

/// Check whether a timestamp is within acceptable freshness (default 5 min).
pub fn check_timestamp(timestamp_ms: i64, max_age_ms: i64) -> bool {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    (now_ms - timestamp_ms).abs() <= max_age_ms
}

/// Convert a URL query string (`a=1&b=2`) into a flat JSON object string
/// for GET-request signature verification.
pub fn query_string_to_json(qs: &str) -> String {
    let mut map = serde_json::Map::new();
    for pair in qs.split('&') {
        if pair.is_empty() {
            continue;
        }
        let mut parts = pair.splitn(2, '=');
        let key = parts.next().unwrap_or("");
        let value = parts.next().unwrap_or("");
        let decoded_key = urlencoding::decode(key).unwrap_or_else(|_| key.into());
        let decoded_value = urlencoding::decode(value).unwrap_or_else(|_| value.into());
        map.insert(
            decoded_key.into_owned(),
            serde_json::Value::String(decoded_value.into_owned()),
        );
    }
    serde_json::to_string(&map).unwrap_or_else(|_| "{}".to_string())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_string_to_json_basic() {
        let qs = "name=alice&age=30&city=NY";
        let json = query_string_to_json(qs);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["name"], "alice");
        assert_eq!(v["age"], "30");
        assert_eq!(v["city"], "NY");
    }

    #[test]
    fn query_string_to_json_encoded() {
        let qs = "greeting=hello%20world&key=a%26b";
        let json = query_string_to_json(qs);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["greeting"], "hello world");
        assert_eq!(v["key"], "a&b");
    }

    #[test]
    fn query_string_empty() {
        let json = query_string_to_json("");
        assert_eq!(json, "{}");
    }

    #[test]
    fn check_timestamp_fresh() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        assert!(check_timestamp(now, 300_000));
        assert!(check_timestamp(now - 100_000, 300_000));
    }

    #[test]
    fn check_timestamp_stale() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        assert!(!check_timestamp(now - 600_000, 300_000));
    }

    #[test]
    fn verify_sign_end_to_end() {
        // Generate a fresh RSA-1024 key for testing.
        use rsa::RsaPrivateKey;
        use rsa::pkcs8::EncodePrivateKey;
        let mut rng = rand::thread_rng();
        let key = RsaPrivateKey::new(&mut rng, 1024).unwrap();
        let private_key_pem = key
            .to_pkcs8_pem(rsa::pkcs8::LineEnding::LF)
            .unwrap()
            .to_string();

        let aes_key = "1234567890abcdef"; // 16-byte AES key
        let body = r#"{"name":"alice","amount":100}"#;
        let timestamp = "1700000000000";

        // RSA-encrypt the AES key.
        let encrypted_aes_key =
            rsa_util::encrypt(aes_key.as_bytes(), &private_key_pem).unwrap();

        // Compute expected signature.
        let sorted_encoded = json_sort::sort_value_and_encode(body).unwrap();
        let plaintext = format!("{sorted_encoded}{timestamp}");
        let encrypted_b64 = aes_util::encrypt(&plaintext, aes_key).unwrap();
        let digest = md5::compute(encrypted_b64.as_bytes());
        let expected_sign = format!("{:x}", digest);

        // Verify.
        let result =
            verify_sign(body, &encrypted_aes_key, &expected_sign, timestamp, &private_key_pem)
                .unwrap();
        assert!(result, "signature should verify");

        // Wrong signature should fail.
        let bad = verify_sign(body, &encrypted_aes_key, "bad", timestamp, &private_key_pem).unwrap();
        assert!(!bad);
    }
}
