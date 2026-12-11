//! The signed body of a grant (SPEC-STAGE2, "What a grant holds"), and the checks a grantee
//! runs before it stores one (SPEC-STAGE2, "Telling the other side").

use iroh::PublicKey;
use serde::{Deserialize, Serialize};

use super::signed::{Context, Signed};
use crate::store::valid_agent_name;

pub const DOCUMENTS_LIST: &str = "documents.list";
pub const DOCUMENTS_READ: &str = "documents.read";
/// A grant for every agent of the contact.
pub const ALL_AGENTS: &str = "*";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GrantBody {
    pub v: u32,
    pub kind: String,
    pub id: String,
    pub version: u64,
    /// Device IDs as 64 hex characters.
    pub grantor: String,
    pub grantee: String,
    /// The grantor's agent that requests are addressed to.
    pub from: String,
    /// The grantee's agent, or `*` for all of them.
    pub to: String,
    #[serde(rename = "do")]
    pub actions: Vec<String>,
    pub label: String,
    /// A time in UTC, or `null` for a grant without end.
    pub expires: Option<String>,
    pub asks_first: bool,
    pub issued: String,
}

/// A label: the folder's name for the other side. The same pattern as an agent name.
pub fn valid_label(label: &str) -> bool {
    valid_agent_name(label)
}

/// A grant ID: `g-` followed by a ULID. Received IDs are only checked for a sane form.
pub fn valid_grant_id(id: &str) -> bool {
    id.len() > 2 && id.len() <= 64 && id.starts_with("g-") && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn valid_time(t: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(t).is_ok()
}

/// Checks 1 to 3 of a received grant: the signature verifies against the device of the
/// connection, `v`, `kind`, `grantor` and `grantee` are right, and `to` and `label` are
/// valid. `None` is answered with `bad_request`, and nothing is stored. Check 4, the version,
/// needs the store.
pub fn check_received(signed: &Signed, remote: &PublicKey, own: &PublicKey) -> Option<GrantBody> {
    let body: GrantBody = signed.open_as(remote, Context::Grant)?;
    let ok = body.v == 1
        && body.kind == "grant"
        && body.grantor == remote.to_string()
        && body.grantee == own.to_string()
        && (body.to == ALL_AGENTS || valid_agent_name(&body.to))
        && valid_label(&body.label)
        // Not listed in the spec's checks, but a grant whose agent cannot be named is useless.
        // The person shares as their own mailbox (SPEC-UI, U6).
        && crate::store::valid_mailbox(&body.from)
        && valid_grant_id(&body.id)
        && body.version >= 1
        && body.expires.as_deref().is_none_or(valid_time)
        && valid_time(&body.issued);
    ok.then_some(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::SecretKey;

    fn body(grantor: &SecretKey, grantee: &PublicKey) -> GrantBody {
        GrantBody {
            v: 1,
            kind: "grant".into(),
            id: "g-01JF2Z8K3M5N7P9Q1R3S5T7V9X".into(),
            version: 2,
            grantor: grantor.public().to_string(),
            grantee: grantee.to_string(),
            from: "books".into(),
            to: "tax".into(),
            actions: vec![DOCUMENTS_LIST.into(), DOCUMENTS_READ.into()],
            label: "receipts".into(),
            expires: Some("2027-01-06T22:59:59Z".into()),
            asks_first: true,
            issued: "2026-12-07T10:00:00Z".into(),
        }
    }

    fn signed(key: &SecretKey, b: &GrantBody) -> Signed {
        Signed::new(key, Context::Grant, &serde_json::to_vec(b).unwrap())
    }

    #[test]
    fn the_body_has_the_spec_form() {
        let (g, e) = (SecretKey::generate(), SecretKey::generate());
        let v: serde_json::Value = serde_json::to_value(body(&g, &e.public())).unwrap();
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        for k in [
            "v",
            "kind",
            "id",
            "version",
            "grantor",
            "grantee",
            "from",
            "to",
            "do",
            "label",
            "expires",
            "asksFirst",
            "issued",
        ] {
            assert!(keys.contains(&k), "{k}");
        }
        assert_eq!(v["do"], serde_json::json!(["documents.list", "documents.read"]));
        let mut no_end = body(&g, &e.public());
        no_end.expires = None;
        assert!(serde_json::to_value(no_end).unwrap()["expires"].is_null(), "null, not left out");
    }

    #[test]
    fn a_good_grant_passes() {
        let (g, e) = (SecretKey::generate(), SecretKey::generate());
        let b = body(&g, &e.public());
        assert_eq!(check_received(&signed(&g, &b), &g.public(), &e.public()), Some(b.clone()));
        let mut all = b;
        all.to = "*".into();
        all.expires = None;
        assert!(check_received(&signed(&g, &all), &g.public(), &e.public()).is_some());
    }

    #[test]
    fn a_grant_signed_by_another_device_fails() {
        let (g, e, other) = (SecretKey::generate(), SecretKey::generate(), SecretKey::generate());
        let b = body(&g, &e.public());
        // Signed by someone else, but naming g as grantor.
        assert_eq!(check_received(&signed(&other, &b), &g.public(), &e.public()), None);
        // Arriving from someone else: the connection's device is not the signer.
        assert_eq!(check_received(&signed(&g, &b), &other.public(), &e.public()), None);
    }

    #[test]
    fn every_field_check_fails_on_its_own() {
        let (g, e, other) = (SecretKey::generate(), SecretKey::generate(), SecretKey::generate());
        type Change<'a> = Box<dyn Fn(&mut GrantBody) + 'a>;
        let cases: Vec<(&str, Change)> = vec![
            ("v", Box::new(|b| b.v = 2)),
            ("kind", Box::new(|b| b.kind = "receipt".into())),
            ("grantor", Box::new(|b| b.grantor = other.public().to_string())),
            ("grantee", Box::new(|b| b.grantee = other.public().to_string())),
            ("to", Box::new(|b| b.to = "<script>".into())),
            ("to empty", Box::new(|b| b.to = String::new())),
            ("label", Box::new(|b| b.label = "../etc".into())),
            ("label case", Box::new(|b| b.label = "Receipts".into())),
            ("from", Box::new(|b| b.from = "Books Agent".into())),
            ("id", Box::new(|b| b.id = "x".into())),
            ("version", Box::new(|b| b.version = 0)),
            ("expires", Box::new(|b| b.expires = Some("soon".into()))),
            ("issued", Box::new(|b| b.issued = "yesterday".into())),
        ];
        for (name, change) in cases {
            let mut b = body(&g, &e.public());
            change(&mut b);
            assert_eq!(check_received(&signed(&g, &b), &g.public(), &e.public()), None, "{name}");
        }
    }

    #[test]
    fn a_body_that_is_not_a_grant_fails() {
        let (g, e) = (SecretKey::generate(), SecretKey::generate());
        let s = Signed::new(&g, Context::Grant, br#"{"v":1,"kind":"grant"}"#);
        assert_eq!(check_received(&s, &g.public(), &e.public()), None);
        // A receipt signature over a grant body is no grant signature.
        let b = serde_json::to_vec(&body(&g, &e.public())).unwrap();
        let s = Signed::new(&g, Context::Receipt, &b);
        assert_eq!(check_received(&s, &g.public(), &e.public()), None);
    }
}
