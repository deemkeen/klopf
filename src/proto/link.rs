//! Link strings and invite secrets.
//!
//! | Kind    | As a link                                          | As a text line               |
//! |---------|----------------------------------------------------|------------------------------|
//! | Invite  | `http://klopf.localhost:7557/i#<device-id>.<secret>` | `klopf:<device-id>.<secret>` |
//! | Address | `http://klopf.localhost:7557/c#<device-id>`          | `klopf:<device-id>`          |
//!
//! In a link, the device ID and the secret are written in base58, which keeps links short
//! and free of characters that look alike. The earlier form, the device ID as 64 hex
//! characters and a 16-byte secret as 26 base32 characters, is still read.

use data_encoding::{BASE32_NOPAD, HEXLOWER};
use iroh::EndpointId;
use sha2::{Digest, Sha256};

/// The bytes of a new invite secret. 80 bits: an invite works once, for 24 hours, and can
/// only be guessed by asking the inviting daemon.
const SECRET_BYTES: usize = 10;
/// The bytes of a secret in the earlier form.
const OLD_SECRET_BYTES: usize = 16;

/// An invite secret: 10 random bytes, written in base58 (13 or 14 characters).
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(Vec<u8>);

impl Secret {
    pub fn generate() -> Self {
        let bytes: [u8; SECRET_BYTES] = rand::random();
        Secret(bytes.to_vec())
    }

    /// Reads a secret in base58, or in the earlier form: 26 base32 characters in any case.
    pub fn parse(s: &str) -> Option<Self> {
        if s.len() == 26 {
            let bytes = BASE32_NOPAD.decode(s.to_ascii_uppercase().as_bytes()).ok()?;
            return (bytes.len() == OLD_SECRET_BYTES).then_some(Secret(bytes));
        }
        let bytes = base58::decode(s)?;
        (bytes.len() == SECRET_BYTES && base58::encode(&bytes) == s).then_some(Secret(bytes))
    }

    /// The secret as it goes into a link: base58, or base32 for one in the earlier form.
    pub fn as_str(&self) -> String {
        if self.0.len() == OLD_SECRET_BYTES {
            BASE32_NOPAD.encode(&self.0).to_ascii_lowercase()
        } else {
            base58::encode(&self.0)
        }
    }

    /// The SHA-256 hash of the bytes, as hex. The only form the inviter stores.
    pub fn hash(&self) -> String {
        HEXLOWER.encode(&Sha256::digest(&self.0))
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Invite secrets never appear in logs.
        f.write_str("Secret(..)")
    }
}

/// Reads a device ID: base58, or 64 hex characters in any letter case.
pub fn parse_device_id(s: &str) -> Option<EndpointId> {
    if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return s.to_ascii_lowercase().parse().ok();
    }
    let bytes = base58::decode(s)?;
    let bytes: [u8; 32] = bytes.try_into().ok()?;
    if base58::encode(&bytes) != s {
        return None;
    }
    EndpointId::from_bytes(&bytes).ok()
}

/// A device ID as it goes into a link: base58, 43 or 44 characters.
pub fn device_in_link(device: EndpointId) -> String {
    base58::encode(device.as_bytes())
}

/// Base58 with the Bitcoin alphabet: no 0, O, I or l.
pub mod base58 {
    const ALPHABET: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

    pub fn encode(bytes: &[u8]) -> String {
        let zeros = bytes.iter().take_while(|b| **b == 0).count();
        // Digits in base 58, least significant first.
        let mut digits: Vec<u8> = Vec::with_capacity(bytes.len() * 138 / 100 + 1);
        for &b in &bytes[zeros..] {
            let mut carry = b as u32;
            for d in digits.iter_mut() {
                carry += (*d as u32) << 8;
                *d = (carry % 58) as u8;
                carry /= 58;
            }
            while carry > 0 {
                digits.push((carry % 58) as u8);
                carry /= 58;
            }
        }
        let mut out = String::with_capacity(zeros + digits.len());
        out.extend(std::iter::repeat_n('1', zeros));
        out.extend(digits.iter().rev().map(|d| ALPHABET[*d as usize] as char));
        out
    }

    pub fn decode(s: &str) -> Option<Vec<u8>> {
        if s.is_empty() || s.len() > 100 {
            return None;
        }
        let zeros = s.bytes().take_while(|c| *c == b'1').count();
        // Bytes, least significant first.
        let mut bytes: Vec<u8> = Vec::with_capacity(s.len());
        for c in s.bytes().skip(zeros) {
            let mut carry = ALPHABET.iter().position(|a| *a == c)? as u32;
            for b in bytes.iter_mut() {
                carry += (*b as u32) * 58;
                *b = (carry & 0xff) as u8;
                carry >>= 8;
            }
            while carry > 0 {
                bytes.push((carry & 0xff) as u8);
                carry >>= 8;
            }
        }
        let mut out = vec![0; zeros];
        out.extend(bytes.iter().rev());
        Some(out)
    }
}

/// What a link string points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub device: EndpointId,
    /// Present for an invite, absent for an address.
    pub secret: Option<Secret>,
}

/// Reads any of the four link strings. Surrounding spaces, quotes and angle brackets are ignored.
pub fn parse_target(input: &str) -> Option<Target> {
    let s = input.trim().trim_matches(|c: char| matches!(c, '<' | '>' | '"' | '\'') || c.is_whitespace());

    if let Some(rest) = strip_prefix_ignore_case(s, "klopf:") {
        return parse_pair(rest);
    }

    let rest = strip_prefix_ignore_case(s, "http://").or_else(|| strip_prefix_ignore_case(s, "https://"))?;
    let (before, fragment) = rest.split_once('#')?;
    let (host, path) = before.split_once('/')?;
    let hostname = host.rsplit_once(':').map_or(host, |(h, _port)| h).to_ascii_lowercase();
    if !matches!(hostname.as_str(), "klopf.localhost" | "localhost" | "127.0.0.1") {
        return None;
    }
    let target = parse_pair(fragment)?;
    match path {
        "i" if target.secret.is_some() => Some(target),
        "c" if target.secret.is_none() => Some(target),
        _ => None,
    }
}

fn parse_pair(s: &str) -> Option<Target> {
    match s.split_once('.') {
        Some((id, secret)) => Some(Target { device: parse_device_id(id)?, secret: Some(Secret::parse(secret)?) }),
        None => Some(Target { device: parse_device_id(s)?, secret: None }),
    }
}

fn strip_prefix_ignore_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| &s[prefix.len()..])
}

/// A link opens on the other person's computer, so it names the default port, whatever
/// port this daemon uses.
pub fn invite_link(device: EndpointId, secret: &Secret) -> String {
    format!("http://klopf.localhost:{}/i#{}.{}", crate::DEFAULT_PORT, device_in_link(device), secret.as_str())
}

pub fn invite_text(device: EndpointId, secret: &Secret) -> String {
    format!("klopf:{}.{}", device_in_link(device), secret.as_str())
}

/// Like [`invite_link`], on the default port.
pub fn address_link(device: EndpointId) -> String {
    format!("http://klopf.localhost:{}/c#{}", crate::DEFAULT_PORT, device_in_link(device))
}

pub fn address_text(device: EndpointId) -> String {
    format!("klopf:{}", device_in_link(device))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id() -> EndpointId {
        iroh::SecretKey::from_bytes(&[7; 32]).public()
    }

    #[test]
    fn base58_round_trips() {
        assert_eq!(base58::encode(b""), "");
        assert_eq!(base58::encode(&[0, 0, 1]), "112");
        assert_eq!(base58::encode(b"hello world"), "StV1DL6CwTryKyV");
        assert_eq!(base58::decode("StV1DL6CwTryKyV").unwrap(), b"hello world");
        assert_eq!(base58::decode("112").unwrap(), [0, 0, 1]);
        for bad in ["", "0", "O", "I", "l", "ab+c"] {
            assert_eq!(base58::decode(bad), None, "{bad:?}");
        }
        for _ in 0..200 {
            let bytes: [u8; 32] = rand::random();
            assert_eq!(base58::decode(&base58::encode(&bytes)).unwrap(), bytes);
        }
    }

    #[test]
    fn secret_shape() {
        let s = Secret::generate();
        assert!((13..=14).contains(&s.as_str().len()), "{}", s.as_str());
        assert_eq!(Secret::parse(&s.as_str()), Some(s.clone()));
        assert_eq!(s.hash().len(), 64);
        assert_ne!(s.hash(), Secret::generate().hash());
        assert_eq!(format!("{s:?}"), "Secret(..)");
    }

    #[test]
    fn earlier_secrets_still_work() {
        let bytes = [9u8; 16];
        let old = BASE32_NOPAD.encode(&bytes).to_ascii_lowercase();
        let s = Secret::parse(&old).unwrap();
        assert_eq!(s.as_str(), old);
        assert_eq!(Secret::parse(&old.to_ascii_uppercase()), Some(s.clone()));
        assert_eq!(s.hash(), HEXLOWER.encode(&Sha256::digest(bytes)), "the same hash as before");
    }

    #[test]
    fn bad_secrets() {
        assert_eq!(Secret::parse(""), None);
        assert_eq!(Secret::parse("mzxw6ytboi2gk3tfn5xgk3tb"), None, "24 characters, as in the spec's example");
        assert_eq!(Secret::parse("mzxw6ytboi2gk3tfn5xgk3tb01"), None, "0 and 1 are not base32");
        assert_eq!(Secret::parse(&base58::encode(&[5; 11])), None, "11 bytes");
        assert_eq!(Secret::parse("0OIl0OIl0OIl0"), None, "not base58");
    }

    #[test]
    fn device_ids_in_both_forms() {
        let d = id();
        let short = device_in_link(d);
        assert!((43..=44).contains(&short.len()));
        assert_eq!(parse_device_id(&short), Some(d));
        assert_eq!(parse_device_id(&d.to_string()), Some(d));
        assert_eq!(parse_device_id(&d.to_string().to_ascii_uppercase()), Some(d));
        assert_eq!(parse_device_id(&short[2..]), None, "too short for 32 bytes");
        assert_eq!(parse_device_id(&base58::encode(&[7; 33])), None, "33 bytes");
        assert_eq!(parse_device_id(&format!("1{short}")), None, "not as it would be written");
    }

    #[test]
    fn links_are_shorter() {
        let s = Secret::generate();
        let d = id();
        assert!(invite_text(d, &s).len() <= 65, "{}", invite_text(d, &s));
        assert!(invite_link(d, &s).len() <= 89, "{}", invite_link(d, &s));
        // The earlier form is still read.
        let old = BASE32_NOPAD.encode(&[3u8; 16]).to_ascii_lowercase();
        let t = parse_target(&format!("http://klopf.localhost:7557/i#{d}.{old}")).unwrap();
        assert_eq!(t.device, d);
        assert_eq!(t.secret.unwrap().as_str(), old);
    }

    #[test]
    fn all_four_forms() {
        let s = Secret::generate();
        let d = id();
        let invite = Target { device: d, secret: Some(s.clone()) };
        let address = Target { device: d, secret: None };
        assert_eq!(parse_target(&invite_link(d, &s)), Some(invite.clone()));
        assert_eq!(parse_target(&invite_text(d, &s)), Some(invite.clone()));
        assert_eq!(parse_target(&address_link(d)), Some(address.clone()));
        assert_eq!(parse_target(&address_text(d)), Some(address.clone()));
    }

    #[test]
    fn lenient_where_it_is_harmless() {
        let s = Secret::generate();
        let d = id();
        let invite = Some(Target { device: d, secret: Some(s.clone()) });
        assert_eq!(parse_target(&format!("  {}\n", invite_text(d, &s))), invite);
        assert_eq!(parse_target(&format!("<{}>", invite_link(d, &s))), invite);
        assert_eq!(parse_target(&invite_text(d, &s).replacen("klopf:", "KLOPF:", 1)), invite);
        assert_eq!(parse_target(&format!("http://localhost:7558/i#{d}.{}", s.as_str())), invite);
        assert_eq!(parse_target(&format!("https://klopf.localhost/i#{d}.{}", s.as_str())), invite);
    }

    #[test]
    fn rejects_what_is_not_a_klopf_link() {
        let s = Secret::generate();
        let d = id();
        for bad in [
            String::new(),
            "hello".into(),
            "klopf:".into(),
            format!("klopf:{}", &d.to_string()[..63]),
            format!("klopf:{d}."),
            // One character too many. With a random secret of 13 characters, one more can
            // still be a valid secret of 10 bytes, just another one; the largest secret
            // has 14 characters, and no 15th fits.
            format!("klopf:{d}.{}x", Secret(vec![0xff; SECRET_BYTES]).as_str()),
            // An invite link without a secret, an address link with one.
            format!("http://klopf.localhost:7557/i#{d}"),
            format!("http://klopf.localhost:7557/c#{d}.{}", s.as_str()),
            // Other hosts and paths.
            format!("http://evil.example/i#{d}.{}", s.as_str()),
            format!("http://klopf.localhost:7557/x#{d}"),
            format!("http://klopf.localhost:7557/c?{d}"),
            format!("ftp://klopf.localhost/c#{d}"),
        ] {
            assert_eq!(parse_target(&bad), None, "{bad:?}");
        }
    }
}
