//! An exported receipt and its check without a daemon (SPEC-STAGE2, "Receipts"): the file
//! `{ "body", "sig", "ack" }` that `klopf receipt show <id> --json` writes, checked by
//! `klopf receipt verify <file>` against the two device IDs in the body.
//!
//! There is no connection here to name the signer, so the body names it: the receipt must
//! verify against `server`, the acknowledgement against `client`. That proves the two
//! devices signed, not who they belong to; the person compares the IDs with the ones they
//! know.

use data_encoding::{BASE64, HEXLOWER};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    link::parse_device_id,
    msg::{DOCUMENTS_READ, ReceiptBody},
    signed::{Context, Signed, verify, verify_ack},
};

/// An exported receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Export {
    pub body: String,
    pub sig: String,
    pub ack: Option<String>,
}

impl Export {
    pub fn new(signed: &Signed, ack: Option<&str>) -> Export {
        Export { body: signed.body.clone(), sig: signed.sig.clone(), ack: ack.map(str::to_owned) }
    }
}

/// A receipt whose signature verified.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    /// The SHA-256 of the body bytes, as hex.
    pub id: String,
    pub body: ReceiptBody,
    /// Whether the acknowledgement is there. If it is there, it verified.
    pub acknowledged: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CheckError {
    #[error("This is not a Klopf receipt.")]
    NotAReceipt,
    #[error("The receipt's signature does not match the serving device. Do not trust it.")]
    BadSignature,
    #[error("The acknowledgement's signature does not match the receiving device. Do not trust it.")]
    BadAck,
}

/// Checks an exported receipt: the body's signature against `server`, then the
/// acknowledgement, if there is one, against `client`.
pub fn check(export: &Export) -> Result<Checked, CheckError> {
    let bytes = BASE64.decode(export.body.as_bytes()).map_err(|_| CheckError::NotAReceipt)?;
    // The signer is named in the body, so the body is read for its name first. Nothing in it
    // counts until the signature verified.
    let body: ReceiptBody = serde_json::from_slice(&bytes).map_err(|_| CheckError::NotAReceipt)?;
    if body.v != 1 || body.kind != "receipt" || body.action != DOCUMENTS_READ {
        return Err(CheckError::NotAReceipt);
    }
    let server = parse_device_id(&body.server).ok_or(CheckError::NotAReceipt)?;
    let client = parse_device_id(&body.client).ok_or(CheckError::NotAReceipt)?;
    if !verify(&server, Context::Receipt, &bytes, &export.sig) {
        return Err(CheckError::BadSignature);
    }
    let hash: [u8; 32] = Sha256::digest(&bytes).into();
    if let Some(ack) = &export.ack
        && !verify_ack(&client, &hash, ack)
    {
        return Err(CheckError::BadAck);
    }
    Ok(Checked { id: HEXLOWER.encode(&hash), body, acknowledged: export.ack.is_some() })
}

#[cfg(test)]
mod tests {
    use iroh::SecretKey;

    use super::*;
    use crate::proto::signed::sign_ack;

    fn body(server: &SecretKey, client: &SecretKey) -> Vec<u8> {
        serde_json::to_vec(&ReceiptBody {
            v: 1,
            kind: "receipt".into(),
            request: "01JF33C0000000000000000000".into(),
            grant: "g-01JF2Z8K3M5N7P9Q1R3S5T7V9X".into(),
            grant_version: 2,
            server: server.public().to_string(),
            client: client.public().to_string(),
            from: "tax".into(),
            to: "books".into(),
            action: DOCUMENTS_READ.into(),
            label: "receipts".into(),
            path: "private/bank-2026.pdf".into(),
            size: 48211,
            sha256: "9c1e".repeat(16),
            approved: true,
            at: "2026-12-07T10:01:02Z".into(),
        })
        .unwrap()
    }

    /// A receipt signed by `server`, acknowledged by `client`.
    fn export(server: &SecretKey, client: &SecretKey, signer: &SecretKey, acker: &SecretKey) -> Export {
        let bytes = body(server, client);
        let signed = Signed::new(signer, Context::Receipt, &bytes);
        let hash: [u8; 32] = Sha256::digest(&bytes).into();
        Export::new(&signed, Some(&sign_ack(acker, &hash)))
    }

    #[test]
    fn a_receipt_with_its_acknowledgement_verifies() {
        let (ben, anna) = (SecretKey::generate(), SecretKey::generate());
        let e = export(&ben, &anna, &ben, &anna);
        let c = check(&e).unwrap();
        assert!(c.acknowledged);
        assert!(c.body.approved);
        assert_eq!(c.body.server, ben.public().to_string());
        assert_eq!(c.id, HEXLOWER.encode(&Signed { body: e.body.clone(), sig: e.sig.clone() }.body_sha256().unwrap()));
        // As a file and back.
        let file = serde_json::to_string(&e).unwrap();
        assert_eq!(check(&serde_json::from_str(&file).unwrap()).unwrap(), c);
    }

    #[test]
    fn one_changed_byte_breaks_it() {
        let (ben, anna) = (SecretKey::generate(), SecretKey::generate());
        let good = export(&ben, &anna, &ben, &anna);
        // In the body: the size, one digit more.
        let mut bytes = BASE64.decode(good.body.as_bytes()).unwrap();
        let at = bytes.windows(5).position(|w| w == b"48211").unwrap();
        bytes[at] = b'5';
        let e = Export { body: BASE64.encode(&bytes), ..good.clone() };
        assert_eq!(check(&e), Err(CheckError::BadSignature));
        // In the signature.
        let mut sig = good.sig.clone().into_bytes();
        let last = sig.len() - 1;
        sig[last] = if sig[last] == b'0' { b'1' } else { b'0' };
        let e = Export { sig: String::from_utf8(sig).unwrap(), ..good.clone() };
        assert_eq!(check(&e), Err(CheckError::BadSignature));
        // In the acknowledgement.
        let mut ack = good.ack.clone().unwrap().into_bytes();
        ack[10] = if ack[10] == b'a' { b'b' } else { b'a' };
        let e = Export { ack: Some(String::from_utf8(ack).unwrap()), ..good };
        assert_eq!(check(&e), Err(CheckError::BadAck));
    }

    #[test]
    fn swapped_devices_do_not_verify() {
        let (ben, anna, eve) = (SecretKey::generate(), SecretKey::generate(), SecretKey::generate());
        // Signed by the client instead of the server, or acknowledged by the server.
        assert_eq!(check(&export(&ben, &anna, &anna, &anna)), Err(CheckError::BadSignature));
        assert_eq!(check(&export(&ben, &anna, &ben, &ben)), Err(CheckError::BadAck));
        // Someone else signs a body that names Ben.
        assert_eq!(check(&export(&ben, &anna, &eve, &anna)), Err(CheckError::BadSignature));
    }

    #[test]
    fn a_receipt_without_acknowledgement_is_reported_as_such() {
        let (ben, anna) = (SecretKey::generate(), SecretKey::generate());
        let e = Export { ack: None, ..export(&ben, &anna, &ben, &anna) };
        assert!(!check(&e).unwrap().acknowledged);
        assert_eq!(check(&Export { body: "not base64!".into(), ..e.clone() }), Err(CheckError::NotAReceipt));
        let grant = Export { body: BASE64.encode(br#"{"v":1,"kind":"grant"}"#), ..e };
        assert_eq!(check(&grant), Err(CheckError::NotAReceipt));
    }
}
