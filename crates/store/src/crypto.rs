//! Field-level encryption for sensitive data (PRD PPL-6).
//! XChaCha20-Poly1305; stored value = 24-byte nonce || ciphertext.
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hrms_core::{Error, Result};
use rand::RngCore;

#[derive(Clone)]
pub struct Crypto {
    key: [u8; 32],
}

impl Crypto {
    pub fn from_key(key: [u8; 32]) -> Self {
        Crypto { key }
    }

    /// A random key (tests, or first run before saving the key file).
    pub fn random() -> Self {
        let mut key = [0u8; 32];
        rand::rng().fill_bytes(&mut key);
        Crypto { key }
    }

    pub fn key_bytes(&self) -> [u8; 32] {
        self.key
    }

    pub fn encrypt(&self, plaintext: &[u8]) -> Result<Vec<u8>> {
        let cipher = XChaCha20Poly1305::new((&self.key).into());
        let mut nonce = [0u8; 24];
        rand::rng().fill_bytes(&mut nonce);
        let mut out = nonce.to_vec();
        out.extend(
            cipher
                .encrypt(XNonce::from_slice(&nonce), plaintext)
                .map_err(|_| Error::internal("encrypt failed"))?,
        );
        Ok(out)
    }

    pub fn decrypt(&self, data: &[u8]) -> Result<Vec<u8>> {
        if data.len() < 24 {
            return Err(Error::internal("ciphertext too short"));
        }
        let cipher = XChaCha20Poly1305::new((&self.key).into());
        let (nonce, ct) = data.split_at(24);
        cipher
            .decrypt(XNonce::from_slice(nonce), ct)
            .map_err(|_| Error::internal("decrypt failed"))
    }

    pub fn encrypt_str(&self, s: &str) -> Result<Vec<u8>> {
        self.encrypt(s.as_bytes())
    }

    pub fn decrypt_str(&self, data: &[u8]) -> Result<String> {
        String::from_utf8(self.decrypt(data)?).map_err(Error::internal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip() {
        let c = Crypto::random();
        let ct = c.encrypt_str("123-45-6789").unwrap();
        assert_ne!(&ct[24..], b"123-45-6789");
        assert_eq!(c.decrypt_str(&ct).unwrap(), "123-45-6789");
        assert!(Crypto::random().decrypt_str(&ct).is_err());
    }
}
