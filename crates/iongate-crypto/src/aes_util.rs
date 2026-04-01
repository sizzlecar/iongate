//! AES-128 / ECB / PKCS5Padding — byte-compatible with Java `AesUtil`.

use aes::cipher::{BlockEncrypt, BlockDecrypt, KeyInit, generic_array::GenericArray};
use aes::Aes128;
use base64::prelude::*;
use std::fmt;

// ---------------------------------------------------------------------------
// Error
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub struct CryptoError(pub String);

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CryptoError: {}", self.0)
    }
}

impl std::error::Error for CryptoError {}

impl From<base64::DecodeError> for CryptoError {
    fn from(e: base64::DecodeError) -> Self {
        CryptoError(format!("base64 decode: {e}"))
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

const BLOCK: usize = 16;

/// PKCS7 pad (== PKCS5 for 16-byte blocks).
fn pkcs7_pad(data: &[u8]) -> Vec<u8> {
    let pad_len = BLOCK - (data.len() % BLOCK);
    let mut out = data.to_vec();
    out.extend(std::iter::repeat(pad_len as u8).take(pad_len));
    out
}

/// PKCS7 unpad.
fn pkcs7_unpad(data: &[u8]) -> Result<&[u8], CryptoError> {
    if data.is_empty() || data.len() % BLOCK != 0 {
        return Err(CryptoError("invalid ciphertext length".into()));
    }
    let pad = *data.last().unwrap() as usize;
    if pad == 0 || pad > BLOCK {
        return Err(CryptoError(format!("invalid padding value: {pad}")));
    }
    if data.len() < pad {
        return Err(CryptoError("padding larger than data".into()));
    }
    for &b in &data[data.len() - pad..] {
        if b as usize != pad {
            return Err(CryptoError("bad pkcs7 padding".into()));
        }
    }
    Ok(&data[..data.len() - pad])
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Encrypt `plaintext` with AES-128/ECB/PKCS5 and return Base64.
pub fn encrypt(plaintext: &str, key: &str) -> Result<String, CryptoError> {
    let ct = encrypt_bytes(plaintext, key)?;
    Ok(BASE64_STANDARD.encode(&ct))
}

/// Encrypt `plaintext` with AES-128/ECB/PKCS5 and return raw bytes.
pub fn encrypt_bytes(plaintext: &str, key: &str) -> Result<Vec<u8>, CryptoError> {
    let key_bytes = key.as_bytes();
    if key_bytes.len() != 16 {
        return Err(CryptoError(format!(
            "AES-128 key must be 16 bytes, got {}",
            key_bytes.len()
        )));
    }
    let cipher = Aes128::new(GenericArray::from_slice(key_bytes));
    let padded = pkcs7_pad(plaintext.as_bytes());
    let mut out = padded;
    for chunk in out.chunks_mut(BLOCK) {
        let block = GenericArray::from_mut_slice(chunk);
        cipher.encrypt_block(block);
    }
    Ok(out)
}

/// Decrypt Base64-encoded AES-128/ECB/PKCS5 ciphertext.
pub fn decrypt(base64_ciphertext: &str, key: &str) -> Result<String, CryptoError> {
    let key_bytes = key.as_bytes();
    if key_bytes.len() != 16 {
        return Err(CryptoError(format!(
            "AES-128 key must be 16 bytes, got {}",
            key_bytes.len()
        )));
    }
    let cipher = Aes128::new(GenericArray::from_slice(key_bytes));
    let mut data = BASE64_STANDARD.decode(base64_ciphertext)?;
    if data.is_empty() || data.len() % BLOCK != 0 {
        return Err(CryptoError("ciphertext length not a multiple of block size".into()));
    }
    for chunk in data.chunks_mut(BLOCK) {
        let block = GenericArray::from_mut_slice(chunk);
        cipher.decrypt_block(block);
    }
    let plain = pkcs7_unpad(&data)?;
    String::from_utf8(plain.to_vec())
        .map_err(|e| CryptoError(format!("UTF-8 decode: {e}")))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "1234567890abcdef";

    #[test]
    fn roundtrip() {
        let pt = "Hello, iongate!";
        let ct = encrypt(pt, KEY).unwrap();
        let got = decrypt(&ct, KEY).unwrap();
        assert_eq!(got, pt);
    }

    #[test]
    fn empty_plaintext() {
        let ct = encrypt("", KEY).unwrap();
        let got = decrypt(&ct, KEY).unwrap();
        assert_eq!(got, "");
    }

    #[test]
    fn chinese_text() {
        let pt = "你好世界";
        let ct = encrypt(pt, KEY).unwrap();
        let got = decrypt(&ct, KEY).unwrap();
        assert_eq!(got, pt);
    }

    #[test]
    fn encrypt_bytes_roundtrip() {
        let pt = "bytes test";
        let ct_bytes = encrypt_bytes(pt, KEY).unwrap();
        let b64 = BASE64_STANDARD.encode(&ct_bytes);
        let got = decrypt(&b64, KEY).unwrap();
        assert_eq!(got, pt);
    }

    #[test]
    fn wrong_key_fails() {
        let ct = encrypt("secret", KEY).unwrap();
        let res = decrypt(&ct, "fedcba0987654321");
        assert!(res.is_err());
    }
}
