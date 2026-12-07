//! Messages of the Klopf protocol and their JSON form.
//!
//! Every frame carries `"v": 1` and `"type"`. Unknown fields are ignored. An unknown `type`,
//! a missing field or a frame that is not JSON is a `bad_request`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{SOFTWARE, VERSIONS, feature, signed::Signed};

/// The current time in UTC, as the protocol writes it: `2026-12-06T16:40:00Z`.
pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// One message, tagged by its `type`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Msg {
    #[serde(rename = "hello")]
    Hello(Hello),
    #[serde(rename = "error")]
    Error(ErrorMsg),
    #[serde(rename = "knock")]
    Knock(Knock),
    #[serde(rename = "knock.reply")]
    KnockReply(KnockReply),
    #[serde(rename = "agents.list")]
    AgentsList(AgentsList),
    #[serde(rename = "agents")]
    Agents(Agents),
    #[serde(rename = "request")]
    Request(Request),
    #[serde(rename = "result")]
    Result(ResultMsg),
    #[serde(rename = "status")]
    Status(StatusMsg),
    #[serde(rename = "grant.offer")]
    GrantOffer(GrantOffer),
    #[serde(rename = "grant.revoke")]
    GrantRevoke(GrantRevoke),
    #[serde(rename = "grants.list")]
    GrantsList(GrantsList),
    #[serde(rename = "grants")]
    Grants(Grants),
}

impl Msg {
    pub fn type_name(&self) -> &'static str {
        match self {
            Msg::Hello(_) => "hello",
            Msg::Error(_) => "error",
            Msg::Knock(_) => "knock",
            Msg::KnockReply(_) => "knock.reply",
            Msg::AgentsList(_) => "agents.list",
            Msg::Agents(_) => "agents",
            Msg::Request(_) => "request",
            Msg::Result(_) => "result",
            Msg::Status(_) => "status",
            Msg::GrantOffer(_) => "grant.offer",
            Msg::GrantRevoke(_) => "grant.revoke",
            Msg::GrantsList(_) => "grants.list",
            Msg::Grants(_) => "grants",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub versions: Vec<u32>,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub software: String,
    /// Present in the answer: every response carries `now`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now: Option<String>,
}

impl Hello {
    /// The hello that opens a connection.
    pub fn request() -> Self {
        Hello {
            versions: VERSIONS.to_vec(),
            features: feature::ALL.iter().map(|f| (*f).to_owned()).collect(),
            software: SOFTWARE.into(),
            now: None,
        }
    }

    /// The hello that answers one.
    pub fn response() -> Self {
        Hello { now: Some(now()), ..Self::request() }
    }

    /// The features of the other side that this build knows, once each. Anything else the
    /// other side lists is dropped, so the list stays short whatever it sends.
    pub fn known_features(&self) -> Vec<&'static str> {
        feature::ALL.iter().copied().filter(|f| self.features.iter().any(|g| g == f)).collect()
    }

    /// The highest version both sides speak.
    pub fn common_version(&self) -> Option<u32> {
        self.versions.iter().copied().filter(|v| VERSIONS.contains(v)).max()
    }
}

/// What a device tells others about itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub name: String,
    pub device: String,
    pub card_version: u32,
}

impl Card {
    /// The longest name or device label kept from another device, in characters.
    pub const MAX_LEN: usize = 64;

    /// Trims and shortens text that came from another device. Control characters are dropped.
    /// Escaping for HTML happens when a page is rendered, not here.
    pub fn sanitized(self) -> Self {
        let clean = |s: String| -> String {
            s.chars().filter(|c| !c.is_control()).take(Self::MAX_LEN).collect::<String>().trim().to_owned()
        };
        Card { name: clean(self.name), device: clean(self.device), card_version: self.card_version }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Knock {
    /// The invite secret, if the knock comes from an invite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invite: Option<String>,
    pub card: Card,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnockState {
    Accepted,
    Pending,
    Declined,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KnockReply {
    pub state: KnockState,
    #[serde(default)]
    pub now: String,
    /// The responder's card. Only sent with `accepted`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<Card>,
}

impl KnockReply {
    pub fn new(state: KnockState, card: Option<Card>) -> Self {
        KnockReply { state, now: now(), card }
    }
}

/// Asks a contact which of its agents we may see.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentsList {}

/// The agents the responder shows to the requester. Hidden agents are never in it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Agents {
    #[serde(default)]
    pub now: String,
    pub agents: Vec<AgentInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentInfo {
    pub name: String,
    #[serde(default)]
    pub description: String,
}

impl Agents {
    /// The most entries kept from another device.
    pub const MAX_KEPT: usize = 500;

    pub fn new(agents: Vec<AgentInfo>) -> Self {
        Agents { now: now(), agents }
    }

    /// What we keep from another device's list: valid names only, once each, with clean
    /// descriptions, and at most [`Self::MAX_KEPT`] of them. Escaping happens when a page is
    /// rendered.
    pub fn sanitized(self) -> Vec<AgentInfo> {
        let mut seen = std::collections::HashSet::new();
        self.agents
            .into_iter()
            .filter(|a| crate::store::valid_agent_name(&a.name) && seen.insert(a.name.clone()))
            .take(Self::MAX_KEPT)
            .map(|a| AgentInfo { description: crate::store::clean_description(&a.description), name: a.name })
            .collect()
    }
}

/// The one action of Stage 1.
pub const MESSAGE_SEND: &str = "message.send";

/// A request from one agent to another. Its `id` is chosen by the sender and makes a retry
/// harmless: the responder stores the pair of device ID and `id` once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: String,
    pub from: String,
    pub to: String,
    #[serde(rename = "do")]
    pub action: String,
    pub args: RequestArgs,
    pub deadline: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestArgs {
    pub text: String,
    #[serde(default)]
    pub reply_to: Option<String>,
}

impl Request {
    /// The longest `id` and `replyTo` accepted, in bytes.
    pub const MAX_ID: usize = 64;
}

/// The answer to a request that was carried out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResultMsg {
    pub id: String,
    pub state: String,
    #[serde(default)]
    pub now: String,
}

impl ResultMsg {
    pub fn done(id: &str) -> Self {
        ResultMsg { id: id.to_owned(), state: "done".into(), now: now() }
    }
}

/// An answer that reports a state that is not final yet, such as `needs_approval`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusMsg {
    pub id: String,
    pub state: String,
    #[serde(default)]
    pub now: String,
}

impl StatusMsg {
    pub fn new(id: &str, state: &str) -> Self {
        StatusMsg { id: id.to_owned(), state: state.to_owned(), now: now() }
    }
}

/// The grantor tells the grantee of a new or changed grant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GrantOffer {
    pub grant: Signed,
}

/// The grantor tells the grantee that a grant ended. `version` is the version of the ended
/// grant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GrantRevoke {
    pub id: String,
    pub version: u64,
}

/// The grantee asks for the full set of active grants it holds from the responder.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GrantsList {}

/// The answer to `grants.list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Grants {
    #[serde(default)]
    pub now: String,
    pub grants: Vec<Signed>,
}

impl Grants {
    pub fn new(grants: Vec<Signed>) -> Self {
        Grants { now: now(), grants }
    }
}

/// A new request ID: a ULID, 26 characters of Crockford base32. The first 10 encode the time
/// in milliseconds, so IDs sort by creation.
pub fn new_id() -> String {
    const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let ms = chrono::Utc::now().timestamp_millis().max(0) as u128 & ((1 << 48) - 1);
    let random: u128 = rand::random::<u128>() & ((1 << 80) - 1);
    let value = (ms << 80) | random;
    (0..26).rev().map(|i| ALPHABET[((value >> (i * 5)) & 31) as usize] as char).collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorMsg {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub code: ErrorCode,
    pub retry: Retry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after: Option<u64>,
    #[serde(default)]
    pub now: String,
}

impl ErrorMsg {
    pub fn new(code: ErrorCode, id: Option<String>) -> Self {
        ErrorMsg { id, code, retry: code.retry(), retry_after: None, now: now() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    UnsupportedVersion,
    UnknownContact,
    NotFound,
    UnknownAction,
    DeadlinePassed,
    Busy,
    TooLarge,
    BadRequest,
    Internal,
    /// A code this build does not know. Never sent.
    #[serde(other)]
    Unknown,
}

impl ErrorCode {
    /// What the sender should do about this error.
    pub fn retry(self) -> Retry {
        match self {
            ErrorCode::Busy | ErrorCode::Internal => Retry::Later,
            ErrorCode::UnsupportedVersion | ErrorCode::UnknownContact | ErrorCode::UnknownAction => Retry::AfterFix,
            ErrorCode::NotFound
            | ErrorCode::DeadlinePassed
            | ErrorCode::TooLarge
            | ErrorCode::BadRequest
            | ErrorCode::Unknown => Retry::Never,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::UnsupportedVersion => "unsupported_version",
            ErrorCode::UnknownContact => "unknown_contact",
            ErrorCode::NotFound => "not_found",
            ErrorCode::UnknownAction => "unknown_action",
            ErrorCode::DeadlinePassed => "deadline_passed",
            ErrorCode::Busy => "busy",
            ErrorCode::TooLarge => "too_large",
            ErrorCode::BadRequest => "bad_request",
            ErrorCode::Internal => "internal",
            ErrorCode::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Retry {
    Later,
    AfterFix,
    /// Only a new grant can change the answer.
    AfterNewGrant,
    /// Also the reading of a value this build does not know.
    #[serde(other)]
    Never,
}

/// A frame that could not be read as a message. Answered with `bad_request`.
#[derive(Debug, Clone, PartialEq)]
pub struct BadFrame {
    /// The `id` of the frame, if it had a readable one, to echo in the error.
    pub id: Option<String>,
}

/// Reads a frame body as a message.
pub fn decode(body: &[u8]) -> Result<Msg, BadFrame> {
    let value: Value = serde_json::from_slice(body).map_err(|_| BadFrame { id: None })?;
    let obj = value.as_object().ok_or(BadFrame { id: None })?;
    let id = obj.get("id").and_then(Value::as_str).map(str::to_owned);
    let bad = || BadFrame { id: id.clone() };
    let ty = obj.get("type").and_then(Value::as_str).ok_or_else(bad)?;
    // `hello` is read whatever its `v` says: it is how the versions are agreed.
    if ty != "hello" && obj.get("v").and_then(Value::as_u64) != Some(1) {
        return Err(bad());
    }
    serde_json::from_value(value).map_err(|_| bad())
}

/// Writes a message as a frame body, with `"v": 1`.
pub fn encode(msg: &Msg) -> Vec<u8> {
    let mut value = serde_json::to_value(msg).expect("messages always serialize");
    value["v"] = Value::from(1);
    serde_json::to_vec(&value).expect("values always serialize")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_has_envelope() {
        let v: Value = serde_json::from_slice(&encode(&Msg::Hello(Hello::request()))).unwrap();
        assert_eq!(v["v"], 1);
        assert_eq!(v["type"], "hello");
        assert_eq!(v["versions"], serde_json::json!([1]));
        assert_eq!(v["software"], SOFTWARE);
        assert!(v.get("now").is_none());
    }

    #[test]
    fn hello_from_spec_parses() {
        let body = br#"{ "v": 1, "type": "hello", "versions": [1], "features": [], "software": "klopf/0.1.0" }"#;
        let Msg::Hello(h) = decode(body).unwrap() else { panic!() };
        assert_eq!(h.common_version(), Some(1));
    }

    #[test]
    fn hello_lists_the_stage_2_features() {
        let v: Value = serde_json::from_slice(&encode(&Msg::Hello(Hello::request()))).unwrap();
        assert_eq!(v["features"], serde_json::json!(["grants", "pin"]));
        let Msg::Hello(h) = decode(&encode(&Msg::Hello(Hello::response()))).unwrap() else { panic!() };
        assert_eq!(h.known_features(), ["grants", "pin"]);
    }

    #[test]
    fn only_known_features_are_kept() {
        let body = br#"{"v":1,"type":"hello","versions":[1],"features":["pin","teleport","pin","grants"]}"#;
        let Msg::Hello(h) = decode(body).unwrap() else { panic!() };
        assert_eq!(h.known_features(), ["grants", "pin"]);
        // A Stage 1 peer lists none.
        let body = br#"{ "v": 1, "type": "hello", "versions": [1], "features": [], "software": "klopf/0.1.0" }"#;
        let Msg::Hello(h) = decode(body).unwrap() else { panic!() };
        assert!(h.known_features().is_empty());
        // Nor does one that leaves the field out.
        let Msg::Hello(h) = decode(br#"{"v":1,"type":"hello","versions":[1]}"#).unwrap() else { panic!() };
        assert!(h.known_features().is_empty());
    }

    #[test]
    fn status_matches_spec() {
        let body = br#"{ "v": 1, "type": "status", "id": "01JF33C...", "state": "needs_approval",
            "now": "2026-12-07T10:01:02Z" }"#;
        let Msg::Status(st) = decode(body).unwrap() else { panic!() };
        assert_eq!(
            st,
            StatusMsg { id: "01JF33C...".into(), state: "needs_approval".into(), now: "2026-12-07T10:01:02Z".into() }
        );
        let again: Value = serde_json::from_slice(&encode(&Msg::Status(st))).unwrap();
        assert_eq!(again, serde_json::from_slice::<Value>(body).unwrap());
        // id and state are needed.
        assert!(decode(br#"{"v":1,"type":"status","state":"needs_approval"}"#).is_err());
        assert!(decode(br#"{"v":1,"type":"status","id":"x"}"#).is_err());
    }

    #[test]
    fn after_new_grant_is_a_retry_value() {
        let body = br#"{"v":1,"type":"error","id":"x","code":"not_found","retry":"after_new_grant","now":"n"}"#;
        let Msg::Error(e) = decode(body).unwrap() else { panic!() };
        assert_eq!(e.retry, Retry::AfterNewGrant);
        let mut e = ErrorMsg::new(ErrorCode::NotFound, None);
        e.retry = Retry::AfterNewGrant;
        let v: Value = serde_json::from_slice(&encode(&Msg::Error(e))).unwrap();
        assert_eq!(v["retry"], "after_new_grant");
    }

    #[test]
    fn grant_messages_match_spec() {
        let body = br#"{ "v": 1, "type": "grant.offer",
            "grant": { "body": "eyJ2IjoxLCJraW5kIjoiZ3JhbnQi...", "sig": "ed25519:9f2c..." } }"#;
        let Msg::GrantOffer(o) = decode(body).unwrap() else { panic!() };
        assert_eq!(o.grant.sig, "ed25519:9f2c...");
        let body = br#"{ "v": 1, "type": "grant.revoke", "id": "g-01JF2Z8K3M5N7P9Q1R3S5T7V9X", "version": 3 }"#;
        let Msg::GrantRevoke(r) = decode(body).unwrap() else { panic!() };
        assert_eq!((r.id.as_str(), r.version), ("g-01JF2Z8K3M5N7P9Q1R3S5T7V9X", 3));
        let body = br#"{ "v": 1, "type": "grants", "now": "2026-12-07T10:00:05Z",
            "grants": [ { "body": "eyJ2IjoxLCJraW5kIjoiZ3JhbnQi...", "sig": "ed25519:9f2c..." } ] }"#;
        let Msg::Grants(g) = decode(body).unwrap() else { panic!() };
        assert_eq!(g.grants.len(), 1);
        let list = encode(&Msg::GrantsList(GrantsList {}));
        assert_eq!(serde_json::from_slice::<Value>(&list).unwrap(), serde_json::json!({"v": 1, "type": "grants.list"}));
        // Missing fields are bad requests.
        assert!(decode(br#"{"v":1,"type":"grant.offer"}"#).is_err());
        assert!(decode(br#"{"v":1,"type":"grant.offer","grant":{"body":"x"}}"#).is_err());
        assert!(decode(br#"{"v":1,"type":"grant.revoke","id":"g-1"}"#).is_err());
        assert!(decode(br#"{"v":1,"type":"grant.revoke","id":"g-1","version":-1}"#).is_err());
    }

    #[test]
    fn no_common_version() {
        let h = Hello { versions: vec![2, 3], ..Hello::request() };
        assert_eq!(h.common_version(), None);
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let body = br#"{"v":1,"type":"hello","versions":[1],"future":{"x":1}}"#;
        assert!(decode(body).is_ok());
    }

    #[test]
    fn unknown_type_is_bad() {
        let body = br#"{"v":1,"type":"teleport","id":"abc"}"#;
        assert_eq!(decode(body), Err(BadFrame { id: Some("abc".into()) }));
    }

    #[test]
    fn missing_field_is_bad() {
        assert!(decode(br#"{"v":1,"type":"hello"}"#).is_err());
        assert!(decode(br#"{"v":1,"type":"error","code":"busy"}"#).is_err());
    }

    #[test]
    fn missing_v_is_bad_except_for_hello() {
        assert!(decode(br#"{"type":"error","code":"busy","retry":"later"}"#).is_err());
        assert!(decode(br#"{"type":"hello","versions":[1]}"#).is_ok());
    }

    #[test]
    fn not_json_is_bad() {
        assert_eq!(decode(b"\xff\xfe"), Err(BadFrame { id: None }));
        assert_eq!(decode(b"[1,2]"), Err(BadFrame { id: None }));
        assert_eq!(decode(b""), Err(BadFrame { id: None }));
    }

    #[test]
    fn error_matches_spec() {
        let mut e = ErrorMsg::new(ErrorCode::NotFound, Some("01JEKQ2T9W6X8Z4M3N7P5R1S0V".into()));
        e.now = "2026-12-06T16:42:01Z".into();
        let got: Value = serde_json::from_slice(&encode(&Msg::Error(e))).unwrap();
        let want: Value = serde_json::from_str(
            r#"{ "v": 1, "type": "error", "id": "01JEKQ2T9W6X8Z4M3N7P5R1S0V",
                 "code": "not_found", "retry": "never", "now": "2026-12-06T16:42:01Z" }"#,
        )
        .unwrap();
        assert_eq!(got, want);
    }

    #[test]
    fn busy_carries_retry_after() {
        let mut e = ErrorMsg::new(ErrorCode::Busy, None);
        e.retry_after = Some(30);
        let v: Value = serde_json::from_slice(&encode(&Msg::Error(e))).unwrap();
        assert_eq!(v["retry"], "later");
        assert_eq!(v["retryAfter"], 30);
    }

    #[test]
    fn unknown_code_and_retry_are_read() {
        let body = br#"{"v":1,"type":"error","code":"gremlins","retry":"someday","now":"x"}"#;
        let Msg::Error(e) = decode(body).unwrap() else { panic!() };
        assert_eq!(e.code, ErrorCode::Unknown);
        assert_eq!(e.retry, Retry::Never);
    }

    #[test]
    fn knock_from_spec_parses() {
        let body = br#"{ "v": 1, "type": "knock", "invite": "mzxw6ytboi2gk3tfn5xgk3tbaa",
            "card": { "name": "Anna", "device": "Office laptop", "cardVersion": 1 } }"#;
        let Msg::Knock(k) = decode(body).unwrap() else { panic!() };
        assert_eq!(k.invite.as_deref(), Some("mzxw6ytboi2gk3tfn5xgk3tbaa"));
        assert_eq!(k.card.name, "Anna");
        assert_eq!(k.card.card_version, 1);
    }

    #[test]
    fn knock_reply_from_spec_parses() {
        let body = br#"{ "v": 1, "type": "knock.reply", "state": "accepted", "now": "2026-12-06T16:40:00Z",
            "card": { "name": "Ben", "device": "Office Mac", "cardVersion": 1 } }"#;
        let Msg::KnockReply(r) = decode(body).unwrap() else { panic!() };
        assert_eq!(r.state, KnockState::Accepted);
        assert_eq!(r.card.unwrap().device, "Office Mac");
    }

    #[test]
    fn knock_without_invite_omits_the_field() {
        let card = Card { name: "A".into(), device: "B".into(), card_version: 1 };
        let v: Value = serde_json::from_slice(&encode(&Msg::Knock(Knock { invite: None, card }))).unwrap();
        assert!(v.get("invite").is_none());
        assert_eq!(v["card"]["cardVersion"], 1);
    }

    #[test]
    fn card_is_sanitized() {
        let c = Card { name: format!("  Ev\u{7}il\n{}", "x".repeat(100)), device: "\u{0}".into(), card_version: 3 }
            .sanitized();
        assert!(c.name.starts_with("Evil"));
        assert_eq!(c.name.chars().count(), Card::MAX_LEN - 2);
        assert_eq!(c.device, "");
    }

    #[test]
    fn agents_from_spec_parses() {
        let body = br#"{ "v": 1, "type": "agents", "now": "2026-12-06T16:41:00Z",
            "agents": [ { "name": "books", "description": "Bookkeeping questions" } ] }"#;
        let Msg::Agents(a) = decode(body).unwrap() else { panic!() };
        assert_eq!(a.agents, [AgentInfo { name: "books".into(), description: "Bookkeeping questions".into() }]);
    }

    #[test]
    fn agents_list_round_trip() {
        let body = encode(&Msg::AgentsList(AgentsList {}));
        let v: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v, serde_json::json!({ "v": 1, "type": "agents.list" }));
        assert_eq!(decode(&body).unwrap(), Msg::AgentsList(AgentsList {}));
    }

    #[test]
    fn received_agents_are_sanitized() {
        let info = |n: &str, d: &str| AgentInfo { name: n.into(), description: d.into() };
        let got = Agents::new(vec![
            info("books", " Book\u{1b}[31mkeeping "),
            info("<script>", "x"),
            info("books", "twice"),
            info("tax", &"y".repeat(1000)),
        ])
        .sanitized();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], info("books", "Book[31mkeeping"));
        assert_eq!(got[1].description.chars().count(), crate::store::MAX_DESCRIPTION);
    }

    #[test]
    fn request_from_spec_parses() {
        let body = br#"{ "v": 1, "type": "request", "id": "01JEKQ2T9W6X8Z4M3N7P5R1S0V",
            "from": "tax", "to": "books", "do": "message.send",
            "args": { "text": "Do you have the November receipts?", "replyTo": null },
            "deadline": "2026-12-07T16:42:00Z" }"#;
        let Msg::Request(r) = decode(body).unwrap() else { panic!() };
        assert_eq!(r.action, MESSAGE_SEND);
        assert_eq!(r.args.reply_to, None);
        assert_eq!(r.to, "books");
        // Without replyTo is the same.
        let body = br#"{"v":1,"type":"request","id":"x","from":"a","to":"b","do":"message.send","args":{"text":""},"deadline":"d"}"#;
        assert!(decode(body).is_ok());
        // Without args or deadline it is a bad request, with its id echoed.
        let body = br#"{"v":1,"type":"request","id":"x","from":"a","to":"b","do":"message.send"}"#;
        assert_eq!(decode(body), Err(BadFrame { id: Some("x".into()) }));
    }

    #[test]
    fn result_matches_spec() {
        let mut r = ResultMsg::done("01JEKQ2T9W6X8Z4M3N7P5R1S0V");
        r.now = "2026-12-06T16:42:01Z".into();
        let got: Value = serde_json::from_slice(&encode(&Msg::Result(r))).unwrap();
        let want: Value = serde_json::from_str(
            r#"{ "v": 1, "type": "result", "id": "01JEKQ2T9W6X8Z4M3N7P5R1S0V", "state": "done", "now": "2026-12-06T16:42:01Z" }"#,
        )
        .unwrap();
        assert_eq!(got, want);
    }

    #[test]
    fn ids_are_ulids() {
        let a = new_id();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let b = new_id();
        assert_eq!(a.len(), 26);
        assert!(a < b, "later IDs sort later");
        assert!(a.bytes().all(|c| c.is_ascii_digit() || c.is_ascii_uppercase()));
        assert_ne!(new_id(), new_id());
    }

    #[test]
    fn now_format() {
        let n = now();
        assert_eq!(n.len(), 20);
        assert!(n.ends_with('Z'));
    }
}
