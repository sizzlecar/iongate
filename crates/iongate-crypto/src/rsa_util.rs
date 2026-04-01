//! RSA-1024 / ECB / PKCS1Padding — byte-compatible with Java `RsaUtil`.
//!
//! Segmented decrypt (128-byte blocks) and encrypt (117-byte blocks) to match
//! the Java implementation.

use base64::prelude::*;
use rsa::pkcs8::DecodePrivateKey;
use rsa::{Pkcs1v15Encrypt, RsaPrivateKey};

use crate::aes_util::CryptoError;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// RSA-1024 ciphertext block size.
const DECRYPT_BLOCK: usize = 128;
/// RSA-1024 plaintext block size (128 - 11 PKCS1 overhead).
const ENCRYPT_BLOCK: usize = 117;

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Segmented RSA decrypt: Base64 input -> plaintext bytes.
pub fn decrypt(base64_ciphertext: &str, private_key_pem: &str) -> Result<Vec<u8>, CryptoError> {
    let key = RsaPrivateKey::from_pkcs8_pem(private_key_pem)
        .map_err(|e| CryptoError(format!("parse private key: {e}")))?;
    let ct = BASE64_STANDARD
        .decode(base64_ciphertext)
        .map_err(|e| CryptoError(format!("base64 decode: {e}")))?;
    let mut plaintext = Vec::new();
    for chunk in ct.chunks(DECRYPT_BLOCK) {
        let pt = key
            .decrypt(Pkcs1v15Encrypt, chunk)
            .map_err(|e| CryptoError(format!("RSA decrypt block: {e}")))?;
        plaintext.extend_from_slice(&pt);
    }
    Ok(plaintext)
}

/// Segmented RSA encrypt: plaintext bytes -> Base64 ciphertext.
pub fn encrypt(plaintext: &[u8], private_key_pem: &str) -> Result<String, CryptoError> {
    let key = RsaPrivateKey::from_pkcs8_pem(private_key_pem)
        .map_err(|e| CryptoError(format!("parse private key: {e}")))?;
    let pub_key = key.to_public_key();
    let mut rng = rand::thread_rng();
    let mut ciphertext = Vec::new();
    for chunk in plaintext.chunks(ENCRYPT_BLOCK) {
        let ct = pub_key
            .encrypt(&mut rng, Pkcs1v15Encrypt, chunk)
            .map_err(|e| CryptoError(format!("RSA encrypt block: {e}")))?;
        ciphertext.extend_from_slice(&ct);
    }
    Ok(BASE64_STANDARD.encode(&ciphertext))
}

/// Convenience: RSA-decrypt a Base64 AES key and return it as a UTF-8 string.
pub fn decrypt_aes_key(
    encrypted_aes_key_b64: &str,
    private_key_pem: &str,
) -> Result<String, CryptoError> {
    let bytes = decrypt(encrypted_aes_key_b64, private_key_pem)?;
    String::from_utf8(bytes).map_err(|e| CryptoError(format!("AES key UTF-8: {e}")))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use rsa::pkcs8::EncodePrivateKey;

    /// Generate a fresh RSA-1024 key and return its PKCS#8 PEM string.
    fn gen_test_key() -> String {
        let mut rng = rand::thread_rng();
        let key = RsaPrivateKey::new(&mut rng, 1024).unwrap();
        key.to_pkcs8_pem(rsa::pkcs8::LineEnding::LF)
            .unwrap()
            .to_string()
    }

    #[test]
    fn encrypt_decrypt_roundtrip() {
        let pem = gen_test_key();
        let plaintext = b"1234567890abcdef";
        let ct_b64 = encrypt(plaintext, &pem).unwrap();
        let pt = decrypt(&ct_b64, &pem).unwrap();
        assert_eq!(pt, plaintext);
    }

    #[test]
    fn decrypt_aes_key_roundtrip() {
        let pem = gen_test_key();
        let aes_key = "0123456789abcdef";
        let ct = encrypt(aes_key.as_bytes(), &pem).unwrap();
        let got = decrypt_aes_key(&ct, &pem).unwrap();
        assert_eq!(got, aes_key);
    }

    #[test]
    fn segmented_encrypt_long_plaintext() {
        let pem = gen_test_key();
        // Longer than 117 bytes to exercise segmentation.
        let pt: Vec<u8> = (0u8..200).collect();
        let ct = encrypt(&pt, &pem).unwrap();
        let got = decrypt(&ct, &pem).unwrap();
        assert_eq!(got, pt);
    }
}
