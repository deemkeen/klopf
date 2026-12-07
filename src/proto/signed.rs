//! Signed bytes (SPEC-STAGE2, "Signed bytes"). A signature covers a fixed first line and then
//! the exact bytes that were sent. Nobody signs or checks JSON that was written out again, and
//! a body is parsed only after its signature has verified.

use data_encoding::{BASE64, HEXLOWER};
use iroh::{PublicKey, SecretKey, Signature};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// What a signature covers before the bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Context {
    Grant,
    Receipt,
    Ack,
}

impl Context {
    pub fn first_line(self) -> &'static [u8] {
        match self {
            Context::Grant => b"klopf-grant-1\n",
            Context::Receipt => b"klopf-receipt-1\n",
            Context::Ack => b"klopf-ack-1\n",
        }
    }
}

const SIG_PREFIX: &str = "ed25519:";

fn signed_bytes(context: Context, bytes: &[u8]) -> Vec<u8> {
    let mut all = context.first_line().to_vec();
    all.extend_from_slice(bytes);
    all
}

/// `ed25519:` and the 64 signature bytes as 128 lowercase hex characters.
pub fn sign(key: &SecretKey, context: Context, bytes: &[u8]) -> String {
    format!("{SIG_PREFIX}{}", HEXLOWER.encode(&key.sign(&signed_bytes(context, bytes)).to_bytes()))
}

/// Whether `sig` is the signature of `signer` over `bytes` in `context`.
pub fn verify(signer: &PublicKey, context: Context, bytes: &[u8], sig: &str) -> bool {
    let Some(hex) = sig.strip_prefix(SIG_PREFIX) else { return false };
    if hex.len() != 128 || hex.bytes().any(|b| b.is_ascii_uppercase()) {
        return false;
    }
    let Ok(raw) = HEXLOWER.decode(hex.as_bytes()) else { return false };
    let Ok(raw): Result<[u8; 64], _> = raw.try_into() else { return false };
    signer.verify(&signed_bytes(context, bytes), &Signature::from_bytes(&raw)).is_ok()
}

/// A body as it travels: standard base64 of UTF-8 JSON, and its signature.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signed {
    pub body: String,
    pub sig: String,
}

impl Signed {
    /// Signs the exact bytes of `body`.
    pub fn new(key: &SecretKey, context: Context, body: &[u8]) -> Signed {
        Signed { body: BASE64.encode(body), sig: sign(key, context, body) }
    }

    /// The body bytes, if the signature of `signer` verifies over them.
    pub fn open(&self, signer: &PublicKey, context: Context) -> Option<Vec<u8>> {
        let bytes = BASE64.decode(self.body.as_bytes()).ok()?;
        verify(signer, context, &bytes, &self.sig).then_some(bytes)
    }

    /// The body parsed as `T`, if the signature verifies. Nothing is parsed before.
    pub fn open_as<T: serde::de::DeserializeOwned>(&self, signer: &PublicKey, context: Context) -> Option<T> {
        serde_json::from_slice(&self.open(signer, context)?).ok()
    }

    /// The ID of a receipt: the SHA-256 of the body bytes, as hex. `None` if the body is not
    /// base64.
    pub fn body_sha256(&self) -> Option<[u8; 32]> {
        let bytes = BASE64.decode(self.body.as_bytes()).ok()?;
        Some(Sha256::digest(&bytes).into())
    }
}

/// The acknowledgement of a receipt: the fetching device signs the SHA-256 of the receipt's
/// body bytes.
pub fn sign_ack(key: &SecretKey, receipt_body_sha256: &[u8; 32]) -> String {
    sign(key, Context::Ack, receipt_body_sha256)
}

pub fn verify_ack(signer: &PublicKey, receipt_body_sha256: &[u8; 32], sig: &str) -> bool {
    verify(signer, Context::Ack, receipt_body_sha256, sig)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> SecretKey {
        SecretKey::generate()
    }

    const GRANT: &[u8] = br#"{"v":1,"kind":"grant","id":"g-01JF2Z8K3M5N7P9Q1R3S5T7V9X","version":2}"#;
    const RECEIPT: &[u8] = br#"{"v":1,"kind":"receipt","request":"01JF33C","size":48211}"#;

    #[test]
    fn a_signature_has_the_spec_form() {
        let sig = sign(&key(), Context::Grant, GRANT);
        assert!(sig.starts_with("ed25519:"));
        assert_eq!(sig.len(), 8 + 128);
        assert!(sig[8..].bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
    }

    #[test]
    fn a_grant_verifies_and_one_changed_byte_does_not() {
        let k = key();
        let signed = Signed::new(&k, Context::Grant, GRANT);
        assert_eq!(signed.open(&k.public(), Context::Grant).as_deref(), Some(GRANT));
        // Every single byte of the body matters.
        for i in 0..GRANT.len() {
            let mut changed = GRANT.to_vec();
            changed[i] ^= 0x01;
            let forged = Signed { body: BASE64.encode(&changed), sig: signed.sig.clone() };
            assert_eq!(forged.open(&k.public(), Context::Grant), None, "byte {i}");
        }
        // And every byte of the signature.
        let raw = signed.sig.as_bytes();
        for i in 8..raw.len() {
            let mut sig = raw.to_vec();
            sig[i] = if sig[i] == b'0' { b'1' } else { b'0' };
            let forged = Signed { body: signed.body.clone(), sig: String::from_utf8(sig).unwrap() };
            assert_eq!(forged.open(&k.public(), Context::Grant), None, "sig byte {i}");
        }
    }

    #[test]
    fn a_receipt_verifies_and_one_changed_byte_does_not() {
        let k = key();
        let signed = Signed::new(&k, Context::Receipt, RECEIPT);
        assert!(signed.open(&k.public(), Context::Receipt).is_some());
        let mut changed = RECEIPT.to_vec();
        *changed.last_mut().unwrap() = b']';
        assert!(!verify(&k.public(), Context::Receipt, &changed, &signed.sig));
    }

    #[test]
    fn an_ack_verifies_and_one_changed_byte_does_not() {
        let k = key();
        let receipt = Signed::new(&key(), Context::Receipt, RECEIPT);
        let hash = receipt.body_sha256().unwrap();
        let ack = sign_ack(&k, &hash);
        assert!(verify_ack(&k.public(), &hash, &ack));
        let mut changed = hash;
        changed[31] ^= 0x80;
        assert!(!verify_ack(&k.public(), &changed, &ack));
    }

    #[test]
    fn the_first_line_binds_the_kind() {
        // A signed grant is no receipt and no acknowledgement, even with the same bytes.
        let k = key();
        let sig = sign(&k, Context::Grant, GRANT);
        assert!(verify(&k.public(), Context::Grant, GRANT, &sig));
        assert!(!verify(&k.public(), Context::Receipt, GRANT, &sig));
        assert!(!verify(&k.public(), Context::Ack, GRANT, &sig));
    }

    #[test]
    fn another_device_cannot_sign_for_one() {
        let (a, b) = (key(), key());
        let signed = Signed::new(&a, Context::Grant, GRANT);
        assert_eq!(signed.open(&b.public(), Context::Grant), None);
    }

    #[test]
    fn written_out_again_is_not_the_same() {
        // The same JSON with other spacing has another signature: bytes, not values, count.
        let k = key();
        let signed = Signed::new(&k, Context::Grant, GRANT);
        let value: serde_json::Value = serde_json::from_slice(GRANT).unwrap();
        let rewritten = serde_json::to_vec_pretty(&value).unwrap();
        assert!(!verify(&k.public(), Context::Grant, &rewritten, &signed.sig));
    }

    #[test]
    fn malformed_signatures_and_bodies_are_refused() {
        let k = key();
        let good = sign(&k, Context::Grant, GRANT);
        for sig in [
            "".to_owned(),
            good[8..].to_owned(),                            // no prefix
            format!("ed448:{}", &good[8..]),                 // other prefix
            good[..good.len() - 2].to_owned(),               // short
            format!("{good}00"),                             // long
            format!("ed25519:{}", good[8..].to_uppercase()), // uppercase hex
            format!("ed25519:{}", "z".repeat(128)),          // not hex
        ] {
            assert!(!verify(&k.public(), Context::Grant, GRANT, &sig), "{sig}");
        }
        let not_base64 = Signed { body: "%%%".into(), sig: good };
        assert_eq!(not_base64.open(&k.public(), Context::Grant), None);
    }

    #[test]
    fn nothing_is_parsed_before_the_signature_verifies() {
        #[derive(Debug, Deserialize)]
        struct Body {
            #[allow(dead_code)]
            v: u32,
        }
        let k = key();
        let signed = Signed::new(&k, Context::Grant, GRANT);
        assert!(signed.open_as::<Body>(&k.public(), Context::Grant).is_some());
        assert!(signed.open_as::<Body>(&key().public(), Context::Grant).is_none());
    }
}
