//! M12: the PIN check (SPEC-STAGE2, "Verifying a contact"), with three daemons. Security code:
//! these tests come first.

mod common;

use common::*;
use iroh::{Endpoint, RelayMode, address_lookup::memory::MemoryLookup, endpoint::presets};
use klopf::{
    daemon::{
        linking::{self, LinkOutcome},
        pin::{self, Verify},
        settings::{self, SettingsUpdate},
    },
    proto::{
        ALPN,
        frame::{read_frame, write_frame},
        link::{Secret, invite_text, parse_target},
        msg::{Card, Hello, Knock, KnockReply, KnockState, Msg, decode, encode},
    },
    store::ContactState,
};
use reqwest::{Method, StatusCode};
use serde_json::json;

/// A PIN that differs from `pin` in its last digit.
fn wrong(pin: &str) -> String {
    let mut digits: Vec<u8> = pin.bytes().collect();
    let last = digits.last_mut().unwrap();
    *last = if *last == b'9' { b'0' } else { *last + 1 };
    String::from_utf8(digits).unwrap()
}

fn verified(d: &TestDaemon, other: &TestDaemon) -> bool {
    contact_of(d, other).is_some_and(|c| c.verified)
}

async fn pair() -> (TestDaemon, TestDaemon, MemoryLookup) {
    let (ben, anna, lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    (ben, anna, lookup)
}

/// Ben creates an invite with a PIN; Anna uses it and is asked for the digits.
async fn pin_invite(ben: &TestDaemon, anna: &TestDaemon) -> (String, String) {
    let invite = linking::create_invite(ben.shared(), true).unwrap();
    let pin = invite.pin.clone().expect("an invite with a PIN carries it");
    assert!(klopf::proto::pin::is_pin(&pin));
    let r = linking::link(anna.shared(), parse_target(&invite.text).unwrap()).await.unwrap();
    assert_eq!(r.outcome, LinkOutcome::PinNeeded);
    assert_eq!(state_of(anna, ben), Some(ContactState::PendingOut));
    assert!(anna.shared().pins.needed(&ben.id().to_string()));
    assert_eq!(state_of(ben, anna), None, "Ben keeps no contact before the PIN check");
    // "This computer", under Advanced, keeps the field until the check is done, also after
    // a reload.
    let (_, home) = page(anna, "/advanced").await;
    assert!(home.contains(klopf::http::text::PIN_NEEDED));
    assert!(home.contains(&format!(r#"action="/contacts/{}/verify""#, ben.id())));
    (invite.text, pin)
}

#[tokio::test]
async fn an_invite_with_a_pin_links_only_with_the_right_digits() {
    let (ben, anna, lookup) = pair().await;
    let (text, pin) = pin_invite(&ben, &anna).await;

    // One wrong try: nothing changes but the count.
    let v = pin::verify(anna.shared(), ben.id(), &wrong(&pin)).await.unwrap();
    assert_eq!(v, Verify::PinWrong { tries_left: 2 });
    assert_eq!(state_of(&ben, &anna), None);
    assert_eq!(state_of(&anna, &ben), Some(ContactState::PendingOut));

    // The right digits, typed with a space as the page shows them.
    let spaced = klopf::proto::pin::spaced(&pin);
    let v = pin::verify(anna.shared(), ben.id(), &spaced).await.unwrap();
    assert_eq!(v, Verify::Verified);
    assert_eq!(state_of(&ben, &anna), Some(ContactState::Accepted));
    assert_eq!(state_of(&anna, &ben), Some(ContactState::Accepted));
    assert!(verified(&ben, &anna) && verified(&anna, &ben), "both sides are verified");
    assert_eq!(contact_of(&anna, &ben).unwrap().name.as_deref(), Some("Ben"), "Anna has Ben's card");
    assert!(!anna.shared().pins.needed(&ben.id().to_string()));

    // The invite is used: a second device cannot use it, even with the PIN.
    let carl = start(&lookup).await;
    set_up(&carl, "Carl", "Laptop");
    let r = linking::link(carl.shared(), parse_target(&text).unwrap()).await.unwrap();
    assert!(matches!(r.outcome, LinkOutcome::InviteRefused | LinkOutcome::Knocked), "{:?}", r.outcome);
    assert_ne!(state_of(&ben, &carl), Some(ContactState::Accepted));
}

/// Ben finished the check, but his `result` got lost on its way back. Anna still knocks with
/// the invite and types the digits again: she must end up linked and verified, as Ben is.
#[tokio::test]
async fn a_lost_result_still_ends_verified_on_both_sides() {
    let (ben, anna, lookup) = pair().await;
    let (_, pin) = pin_invite(&ben, &anna).await;
    let secret = contact_of(&anna, &ben).unwrap().invite.expect("Anna knocks with the invite");
    assert_eq!(pin::verify(anna.shared(), ben.id(), &pin).await.unwrap(), Verify::Verified);

    // Anna's side as it was before the lost `result`: still knocking, not verified.
    let lose_result = |anna: &TestDaemon| {
        let db = rusqlite::Connection::open(anna.dir.path().join("klopf.sqlite")).unwrap();
        db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
        db.execute(
            "UPDATE contacts SET state = 'pending_out', invite = ?2, verified_at = NULL WHERE device_id = ?1",
            rusqlite::params![ben.id().to_string(), secret],
        )
        .unwrap();
    };
    lose_result(&anna);
    assert!(!verified(&anna, &ben));

    // Within Ben's 60 seconds, Anna's repeated confirmation gets the same `result`.
    assert_eq!(pin::verify(anna.shared(), ben.id(), &pin).await.unwrap(), Verify::Verified);
    assert_eq!(state_of(&anna, &ben), Some(ContactState::Accepted));
    assert!(verified(&anna, &ben) && verified(&ben, &anna), "both sides are verified");
    assert!(!anna.shared().pins.needed(&ben.id().to_string()));

    // Without a confirmation to repeat, being accepted proves nothing: linked, not verified.
    let anna = restart(anna, &lookup).await;
    lose_result(&anna);
    assert_eq!(pin::verify(anna.shared(), ben.id(), &pin).await.unwrap(), Verify::NoPin);
    assert_eq!(state_of(&anna, &ben), Some(ContactState::Accepted));
    assert!(!verified(&anna, &ben), "Anna is not marked verified without proof");
    assert!(!anna.shared().pins.needed(&ben.id().to_string()));
}

#[tokio::test]
async fn three_wrong_tries_end_the_invite() {
    let (ben, anna, _l) = pair().await;
    let (text, pin) = pin_invite(&ben, &anna).await;

    let bad = wrong(&pin);
    assert_eq!(pin::verify(anna.shared(), ben.id(), &bad).await.unwrap(), Verify::PinWrong { tries_left: 2 });
    assert_eq!(pin::verify(anna.shared(), ben.id(), &bad).await.unwrap(), Verify::PinWrong { tries_left: 1 });
    assert_eq!(pin::verify(anna.shared(), ben.id(), &bad).await.unwrap(), Verify::InviteEnded);
    assert_eq!(state_of(&anna, &ben), None, "Anna stops knocking with the ended invite");
    assert_eq!(state_of(&ben, &anna), None);

    // Ben counts the third, unfinished run when the next one starts: even the right PIN
    // does not open the invite now.
    let r = linking::link(anna.shared(), parse_target(&text).unwrap()).await.unwrap();
    if r.outcome == LinkOutcome::PinNeeded {
        let v = pin::verify(anna.shared(), ben.id(), &pin).await.unwrap();
        assert_eq!(v, Verify::InviteEnded);
    }
    assert_ne!(state_of(&ben, &anna), Some(ContactState::Accepted));
    assert!(!verified(&ben, &anna));
    let notices = ben.shared().store.invite_notices_since("2000-01-01T00:00:00Z").unwrap();
    assert!(
        notices.iter().any(|n| n.outdated_name.is_none()),
        "Klopf's conversation tells about the three wrong tries: {notices:?}"
    );
    let (_, home) = page(&ben, "/").await;
    assert!(home.contains(klopf::http::text::PIN_FAILED_THREE_TIMES));
}

#[tokio::test]
async fn a_pin_for_an_existing_contact_marks_both_sides_verified() {
    let (ben, anna, _l) = pair().await;
    link_by_invite(&ben, &anna).await;
    assert!(!verified(&ben, &anna) && !verified(&anna, &ben));

    // No PIN yet on Ben's side.
    assert_eq!(pin::verify(anna.shared(), ben.id(), "123456").await.unwrap(), Verify::NoPin);

    // Through the API, as the CLI and the page do it.
    let (status, created) = api(&ben, Method::POST, &format!("/contacts/{}/pin", anna.id()), None).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let pin = created["pin"].as_str().unwrap().to_owned();
    assert!(created["expiresAt"].is_string());

    let (_, answer) =
        api(&anna, Method::POST, &format!("/contacts/{}/verify", ben.id()), Some(json!({ "pin": wrong(&pin) }))).await;
    assert_eq!(answer["state"], "pin_wrong");
    assert_eq!(answer["triesLeft"], 2);
    assert_eq!(answer["message"], "That PIN is not right. 2 tries left.");

    let (status, answer) =
        api(&anna, Method::POST, &format!("/contacts/{}/verify", ben.id()), Some(json!({ "pin": "12345" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");

    let (_, answer) =
        api(&anna, Method::POST, &format!("/contacts/{}/verify", ben.id()), Some(json!({ "pin": pin }))).await;
    assert_eq!(answer["state"], "verified", "{answer}");
    assert!(verified(&ben, &anna) && verified(&anna, &ben));

    // The PIN is used up.
    assert_eq!(pin::verify(anna.shared(), ben.id(), &pin).await.unwrap(), Verify::NoPin);
    let (_, page_html) = page(&anna, &format!("/contacts/{}/sheet", ben.id())).await;
    assert!(page_html.contains("checked with a PIN on"), "{page_html}");
}

#[tokio::test]
async fn three_wrong_tries_end_a_contact_pin() {
    let (ben, anna, _l) = pair().await;
    link_by_invite(&ben, &anna).await;
    let (pin, _) = pin::create_contact_pin(ben.shared(), &anna.id().to_string()).unwrap();
    let bad = wrong(&pin);
    assert_eq!(pin::verify(anna.shared(), ben.id(), &bad).await.unwrap(), Verify::PinWrong { tries_left: 2 });
    assert_eq!(pin::verify(anna.shared(), ben.id(), &bad).await.unwrap(), Verify::PinWrong { tries_left: 1 });
    assert_eq!(pin::verify(anna.shared(), ben.id(), &bad).await.unwrap(), Verify::PinWrong { tries_left: 0 });
    // The next run counts the third on Ben's side, and the PIN is gone.
    assert_eq!(pin::verify(anna.shared(), ben.id(), &pin).await.unwrap(), Verify::NoPin);
    assert!(!verified(&ben, &anna) && !verified(&anna, &ben));
}

/// Mallory got the invite text on its way and put her own device in it. She knocks at Ben
/// with Ben's invite, and passes every frame of Anna's check on to Ben. Anna types Ben's PIN.
#[tokio::test]
async fn a_device_in_the_middle_cannot_complete_the_check() {
    let (ben, anna, lookup) = pair().await;
    let invite = linking::create_invite(ben.shared(), true).unwrap();
    let ben_secret = parse_target(&invite.text).unwrap().secret.unwrap();
    let pin = invite.pin.clone().unwrap();

    let mallory = relay(&lookup, ben.id(), ben_secret).await;
    // Anna got a changed invite: Mallory's device with some secret.
    let changed = invite_text(mallory, &Secret::generate());
    let r = linking::link(anna.shared(), parse_target(&changed).unwrap()).await.unwrap();
    assert_eq!(r.outcome, LinkOutcome::PinNeeded, "Mallory says the invite needs a PIN");

    let v = pin::verify(anna.shared(), mallory, &pin).await.unwrap();
    assert_eq!(v, Verify::PinWrong { tries_left: 2 }, "the keys differ, so Ben's confirmation does not fit");
    assert_ne!(contact_of(&anna, &ben).map(|c| c.state), Some(ContactState::Accepted));
    let anna_sees = anna.shared().store.contact(&mallory.to_string()).unwrap().unwrap();
    assert!(!anna_sees.verified && anna_sees.state != ContactState::Accepted);
    let ben_sees = ben.shared().store.contact(&mallory.to_string()).unwrap();
    assert!(ben_sees.is_none_or(|c| c.state != ContactState::Accepted && !c.verified), "Ben did not link Mallory");
}

/// Mallory: reserves Ben's invite for herself, then answers Anna and passes `pin.start` and
/// `pin.confirm` on to Ben, and Ben's answers back.
async fn relay(lookup: &MemoryLookup, ben: iroh::EndpointId, secret: Secret) -> iroh::EndpointId {
    let ep = Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .address_lookup(lookup.clone())
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await
        .unwrap();
    lookup.add_endpoint_info(ep.addr());
    let to_ben = ep.connect(ben, ALPN).await.unwrap();
    let hello = encode(&Msg::Hello(Hello::request()));
    assert!(matches!(raw_exchange(&to_ben, &framed(&hello)).await, Some(Msg::Hello(_))));
    let card = Card { name: "Anna".into(), device: "Laptop".into(), card_version: 1 };
    let knock = encode(&Msg::Knock(Knock { invite: Some(secret.as_str()), card }));
    match raw_exchange(&to_ben, &framed(&knock)).await {
        Some(Msg::KnockReply(r)) => assert_eq!(r.state, KnockState::Pin, "Ben reserved the invite for Mallory"),
        other => panic!("{other:?}"),
    }
    let id = ep.id();
    tokio::spawn(async move {
        while let Some(incoming) = ep.accept().await {
            let Ok(conn) = incoming.await else { continue };
            let to_ben = to_ben.clone();
            tokio::spawn(async move {
                while let Ok((mut send, mut recv)) = conn.accept_bi().await {
                    let Ok(body) = read_frame(&mut recv).await else { continue };
                    let answer = match decode(&body).unwrap() {
                        Msg::Hello(_) => Msg::Hello(Hello::response()),
                        Msg::Knock(_) => Msg::KnockReply(KnockReply::new(KnockState::Pin, None)),
                        m @ (Msg::PinStart(_) | Msg::PinConfirm(_)) => {
                            raw_exchange(&to_ben, &framed(&encode(&m))).await.expect("Ben answers")
                        }
                        other => panic!("Mallory did not expect {}", other.type_name()),
                    };
                    let _ = write_frame(&mut send, &encode(&answer)).await;
                    let _ = send.finish();
                }
            });
        }
    });
    id
}

#[tokio::test]
async fn verified_only_blocks_sharing_with_an_unverified_contact() {
    let (ben, anna, _l) = pair().await;
    link_by_invite(&ben, &anna).await;
    klopf::daemon::agents::add(ben.shared(), "books", "Receipts").unwrap().unwrap();
    let update = SettingsUpdate { verified_only: Some(true), ..Default::default() };
    settings::apply(ben.shared(), update).unwrap().unwrap();

    let folder = tempfile::Builder::new().prefix("klopf-pin").tempdir().unwrap();
    let body = json!({
        "contact": anna.id().to_string(), "agent": "books", "toAgent": "tax", "label": "receipts",
        "path": folder.path().canonicalize().unwrap().to_string_lossy(), "expires": null, "exceptions": [],
    });
    let (status, answer) = api(&ben, Method::POST, "/grants", Some(body.clone())).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(answer["error"], "Verify Anna first.");
    assert!(ben.shared().store.grants(klopf::store::GrantDirection::Given, None).unwrap().is_empty());

    let (pin, _) = pin::create_contact_pin(ben.shared(), &anna.id().to_string()).unwrap();
    assert_eq!(pin::verify(anna.shared(), ben.id(), &pin).await.unwrap(), Verify::Verified);
    let (status, answer) = api(&ben, Method::POST, "/grants", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
}

#[tokio::test]
async fn a_device_without_the_pin_check_is_declined_and_the_invite_stays_open() {
    let (ben, _anna, lookup) = pair().await;
    let invite = linking::create_invite(ben.shared(), true).unwrap();
    let secret = parse_target(&invite.text).unwrap().secret.unwrap();
    let ep = raw_endpoint(&lookup).await;
    let conn = raw_connect(&ep, ben.id()).await;
    let hello = Hello { features: vec!["grants".into()], ..Hello::request() };
    assert!(matches!(raw_exchange(&conn, &framed(&encode(&Msg::Hello(hello)))).await, Some(Msg::Hello(_))));
    let card = Card { name: "Old Klopf".into(), device: "Laptop".into(), card_version: 1 };
    let knock = encode(&Msg::Knock(Knock { invite: Some(secret.as_str()), card }));
    match raw_exchange(&conn, &framed(&knock)).await {
        Some(Msg::KnockReply(r)) => assert_eq!(r.state, KnockState::Declined),
        other => panic!("{other:?}"),
    }
    assert!(
        ben.shared().store.contact(&ep.id().to_string()).unwrap().is_none_or(|c| c.state != ContactState::Accepted)
    );
    let notices = ben.shared().store.invite_notices_since("2000-01-01T00:00:00Z").unwrap();
    assert!(notices.iter().any(|n| n.outdated_name.as_deref() == Some("Old Klopf")), "{notices:?}");
    // The invite still works for a device with the PIN check.
    let carl = start(&lookup).await;
    set_up(&carl, "Carl", "Laptop");
    let r = linking::link(carl.shared(), parse_target(&invite.text).unwrap()).await.unwrap();
    assert_eq!(r.outcome, LinkOutcome::PinNeeded);
}
