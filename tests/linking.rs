//! M2: linking by invite and by address, with Open, Decline and Block.

mod common;

use common::*;
use iroh::address_lookup::memory::MemoryLookup;
use klopf::{
    daemon::{
        Config, Daemon, Network,
        linking::{self, LinkError, LinkOutcome},
        settings::{self, SettingsUpdate},
    },
    proto::{
        link::{Secret, Target, address_text, parse_target},
        msg::{Card, ErrorCode, Hello, Knock, Msg, encode},
    },
    store::{ContactState, LinkedVia},
};

fn address(d: &TestDaemon) -> Target {
    parse_target(&address_text(d.id())).unwrap()
}

async fn pair(a: &str, b: &str) -> (TestDaemon, TestDaemon, MemoryLookup) {
    let (x, y, lookup) = start_pair().await;
    set_up(&x, a, "Office Mac");
    set_up(&y, b, "Office laptop");
    (x, y, lookup)
}

#[tokio::test]
async fn link_by_invite() {
    let (ben, anna, _l) = pair("Ben", "Anna").await;

    let invite = linking::create_invite(ben.shared(), false).unwrap();
    assert!(invite.url.starts_with("http://klopf.localhost:7557/i#"));
    assert!(invite.text.starts_with("klopf:"));

    let r = linking::link(anna.shared(), parse_target(&invite.url).unwrap()).await.unwrap();
    assert_eq!(r.outcome, LinkOutcome::Linked);

    let ben_at_anna = contact_of(&anna, &ben).unwrap();
    assert_eq!(ben_at_anna.state, ContactState::Accepted);
    assert_eq!(ben_at_anna.name.as_deref(), Some("Ben"));
    assert_eq!(ben_at_anna.device_label.as_deref(), Some("Office Mac"));
    assert_eq!(ben_at_anna.linked_via, Some(LinkedVia::Invite));
    assert_eq!(ben_at_anna.invite, None, "the secret is forgotten once used");

    let anna_at_ben = contact_of(&ben, &anna).unwrap();
    assert_eq!(anna_at_ben.state, ContactState::Accepted);
    assert_eq!(anna_at_ben.name.as_deref(), Some("Anna"));
    assert_eq!(anna_at_ben.linked_via, Some(LinkedVia::Invite));

    // Linking again is harmless.
    let again = linking::link(anna.shared(), parse_target(&invite.text).unwrap()).await.unwrap();
    assert_eq!(again.outcome, LinkOutcome::Linked);
}

#[tokio::test]
async fn used_invite_is_refused_and_becomes_a_knock() {
    let (ben, anna, lookup) = pair("Ben", "Anna").await;
    let eve = start(&lookup).await;
    set_up(&eve, "Eve", "Phone");

    let invite = linking::create_invite(ben.shared(), false).unwrap();
    let target = parse_target(&invite.text).unwrap();
    assert_eq!(linking::link(anna.shared(), target.clone()).await.unwrap().outcome, LinkOutcome::Linked);

    let r = linking::link(eve.shared(), target).await.unwrap();
    assert_eq!(r.outcome, LinkOutcome::InviteRefused);
    assert_eq!(state_of(&eve, &ben), Some(ContactState::PendingOut));
    assert_eq!(state_of(&ben, &eve), Some(ContactState::PendingIn));
    assert_eq!(contact_of(&eve, &ben).unwrap().invite, None, "a refused secret is not sent again");
}

#[tokio::test]
async fn expired_and_unknown_invites_are_refused() {
    let (ben, anna, _l) = pair("Ben", "Anna").await;
    let secret = Secret::generate();
    ben.shared().store.add_invite(&secret.hash(), "2026-01-01T00:00:00Z", "2026-01-02T00:00:00Z").unwrap();

    let r = linking::link(anna.shared(), Target { device: ben.id(), secret: Some(secret) }).await.unwrap();
    assert_eq!(r.outcome, LinkOutcome::InviteRefused);
    assert_eq!(state_of(&ben, &anna), Some(ContactState::PendingIn));

    // A made-up secret is treated the same way.
    let (carl, dora, _l) = pair("Carl", "Dora").await;
    let r = linking::link(dora.shared(), Target { device: carl.id(), secret: Some(Secret::generate()) }).await.unwrap();
    assert_eq!(r.outcome, LinkOutcome::InviteRefused);
}

#[tokio::test]
async fn link_by_address_after_open() {
    let (ben, anna, _l) = pair("Ben", "Anna").await;

    let r = linking::link(anna.shared(), address(&ben)).await.unwrap();
    assert_eq!(r.outcome, LinkOutcome::Knocked);
    assert_eq!(state_of(&anna, &ben), Some(ContactState::PendingOut));
    let knock = contact_of(&ben, &anna).unwrap();
    assert_eq!(knock.state, ContactState::PendingIn);
    assert_eq!(knock.name.as_deref(), Some("Anna"));
    assert_eq!(ben.shared().store.pending_knocks().unwrap(), 1);

    // Anna's repeated knock is harmless.
    let r = linking::link(anna.shared(), address(&ben)).await.unwrap();
    assert_eq!(r.outcome, LinkOutcome::Knocked);
    assert_eq!(ben.shared().store.pending_knocks().unwrap(), 1, "one pending knock per device");

    // Ben opens: his knock back is mutual consent.
    let r = linking::open(ben.shared(), anna.id()).await.unwrap();
    assert_eq!(r.outcome, LinkOutcome::Linked);
    assert_eq!(state_of(&ben, &anna), Some(ContactState::Accepted));
    assert_eq!(state_of(&anna, &ben), Some(ContactState::Accepted), "Anna does not wait for her next retry");
    assert_eq!(contact_of(&anna, &ben).unwrap().name.as_deref(), Some("Ben"));
    assert_eq!(contact_of(&anna, &ben).unwrap().linked_via, Some(LinkedVia::Address));
}

#[tokio::test]
async fn declined_knock_stops_the_knocker() {
    let (ben, anna, _l) = pair("Ben", "Anna").await;
    linking::link(anna.shared(), address(&ben)).await.unwrap();
    assert!(ben.shared().store.refuse_contact(&anna.id().to_string(), ContactState::Declined).unwrap());

    // Anna's next retry, about a second later, gets `declined` and she stops.
    assert!(eventually(15, || state_of(&anna, &ben).is_none()).await, "Anna still knocks");
    assert_eq!(state_of(&ben, &anna), Some(ContactState::Declined));

    // Knocking again gets declined at once.
    let r = linking::link(anna.shared(), address(&ben)).await.unwrap();
    assert_eq!(r.outcome, LinkOutcome::Declined);

    // An invite overrides a decline.
    let invite = linking::create_invite(ben.shared(), false).unwrap();
    let r = linking::link(anna.shared(), parse_target(&invite.url).unwrap()).await.unwrap();
    assert_eq!(r.outcome, LinkOutcome::Linked);
}

#[tokio::test]
async fn blocked_device_gets_no_answer() {
    let (ben, anna, _l) = pair("Ben", "Anna").await;
    linking::link(anna.shared(), address(&ben)).await.unwrap();
    ben.shared().store.refuse_contact(&anna.id().to_string(), ContactState::Blocked).unwrap();

    // Anna keeps knocking and hears nothing; she cannot tell a block from being offline.
    let tries_before = contact_of(&anna, &ben).unwrap().knock_tries;
    assert!(eventually(15, || contact_of(&anna, &ben).unwrap().knock_tries > tries_before).await);
    assert_eq!(state_of(&anna, &ben), Some(ContactState::PendingOut));

    // Not even an invite helps.
    let invite = linking::create_invite(ben.shared(), false).unwrap();
    let r = linking::link(anna.shared(), parse_target(&invite.url).unwrap()).await.unwrap();
    assert_eq!(r.outcome, LinkOutcome::Knocked);
    assert_eq!(state_of(&ben, &anna), Some(ContactState::Blocked));

    // And Ben cannot link with someone he blocked without removing the block first.
    let err = linking::link(ben.shared(), address(&anna)).await.unwrap_err();
    assert!(matches!(err, LinkError::Blocked));
}

#[tokio::test]
async fn knock_arrives_once_the_other_side_is_back() {
    let lookup = MemoryLookup::new();
    let ben = start(&lookup).await;
    set_up(&ben, "Ben", "Office Mac");
    let anna = start(&lookup).await;
    set_up(&anna, "Anna", "Office laptop");
    let invite = linking::create_invite(ben.shared(), false).unwrap();
    let ben_id = ben.id();
    let ben_dir = ben.dir.path().to_path_buf();
    let TestDaemon { daemon, dir: ben_tmp } = ben;
    daemon.shutdown().await;

    // Ben is offline: Anna's invite waits in her store, with the secret.
    let r = linking::link(anna.shared(), parse_target(&invite.url).unwrap()).await.unwrap();
    assert_eq!(r.outcome, LinkOutcome::Knocked);
    let waiting = anna.shared().store.contact(&ben_id.to_string()).unwrap().unwrap();
    assert_eq!(waiting.state, ContactState::PendingOut);
    assert!(waiting.invite.is_some());

    // Ben comes back. Anna's next retry uses the invite.
    let ben = Daemon::start(Config {
        data_dir: ben_dir,
        http_port: 0,
        network: Network::Local(lookup.clone()),
        running_dir: None,
        notifier: klopf::daemon::notices::Notifier::record(),
        run_timing: Default::default(),
        peer_lookup: Default::default(),
    })
    .await
    .unwrap();
    let id = ben_id.to_string();
    assert!(
        eventually(30, || anna.shared().store.contact(&id).unwrap().map(|c| c.state) == Some(ContactState::Accepted))
            .await,
        "Anna's retry did not link"
    );
    let anna_at_ben = ben.shared().store.contact(&anna.id().to_string()).unwrap().unwrap();
    assert_eq!(anna_at_ben.state, ContactState::Accepted);
    assert_eq!(anna_at_ben.linked_via, Some(LinkedVia::Invite));
    ben.shutdown().await;
    drop(ben_tmp);
}

#[tokio::test]
async fn invite_only_drops_address_knocks() {
    let (ben, anna, _l) = pair("Ben", "Anna").await;
    let on = SettingsUpdate { invite_only: Some(true), ..Default::default() };
    settings::apply(ben.shared(), on).unwrap().unwrap();

    let r = linking::link(anna.shared(), address(&ben)).await.unwrap();
    assert_eq!(r.outcome, LinkOutcome::Knocked, "no answer looks like offline");
    assert_eq!(state_of(&ben, &anna), None);

    let invite = linking::create_invite(ben.shared(), false).unwrap();
    let r = linking::link(anna.shared(), parse_target(&invite.url).unwrap()).await.unwrap();
    assert_eq!(r.outcome, LinkOutcome::Linked);
}

#[tokio::test]
async fn invite_only_also_drops_knocks_that_were_already_waiting() {
    let (ben, anna, _l) = pair("Ben", "Anna").await;
    linking::link(anna.shared(), address(&ben)).await.unwrap();
    assert_eq!(state_of(&ben, &anna), Some(ContactState::PendingIn));

    let on = SettingsUpdate { invite_only: Some(true), ..Default::default() };
    settings::apply(ben.shared(), on).unwrap().unwrap();

    // Anna knocks again, without a secret: no answer at all.
    let conn = anna.shared().endpoint.connect(ben.id(), klopf::proto::ALPN).await.unwrap();
    let hello = framed(&encode(&Msg::Hello(Hello::request())));
    assert!(matches!(raw_exchange(&conn, &hello).await, Some(Msg::Hello(_))));
    let card = Card { name: "Anna".into(), device: "Laptop".into(), card_version: 1 };
    let knock = framed(&encode(&Msg::Knock(Knock { invite: None, card })));
    assert_eq!(raw_exchange(&conn, &knock).await, None, "dropped, not answered with pending");
    assert_eq!(state_of(&ben, &anna), Some(ContactState::PendingIn), "Ben can still open the door himself");
}

#[tokio::test]
async fn at_most_20_pending_knocks() {
    let (ben, _anna, lookup) = pair("Ben", "Anna").await;
    let card = Card { name: "Stranger".into(), device: "Box".into(), card_version: 1 };
    let knock = framed(&encode(&Msg::Knock(Knock { invite: None, card })));
    let hello = framed(&encode(&Msg::Hello(Hello::request())));

    for i in 0..21 {
        let ep = raw_endpoint(&lookup).await;
        let conn = raw_connect(&ep, ben.id()).await;
        assert!(matches!(raw_exchange(&conn, &hello).await, Some(Msg::Hello(_))));
        let answer = raw_exchange(&conn, &knock).await;
        match (i, answer) {
            (0..20, Some(Msg::KnockReply(r))) => assert_eq!(r.state, klopf::proto::msg::KnockState::Pending),
            (20, Some(Msg::Error(e))) => {
                assert_eq!(e.code, ErrorCode::Busy);
                assert!(e.retry_after.is_some());
            }
            (i, other) => panic!("knock {i}: {other:?}"),
        }
    }
    assert_eq!(ben.shared().store.pending_knocks().unwrap(), 20);
}

#[tokio::test]
async fn own_address_and_setup() {
    let (ben, anna, lookup) = pair("Ben", "Anna").await;
    assert!(matches!(linking::link(ben.shared(), address(&ben)).await, Err(LinkError::OwnDevice)));

    let fresh = start(&lookup).await;
    assert!(matches!(linking::link(fresh.shared(), address(&anna)).await, Err(LinkError::NotSetUp)));
}

#[tokio::test]
async fn links_survive_a_restart() {
    let lookup = MemoryLookup::new();
    let ben = start(&lookup).await;
    set_up(&ben, "Ben", "Office Mac");
    let anna = start(&lookup).await;
    set_up(&anna, "Anna", "Office laptop");
    let invite = linking::create_invite(ben.shared(), false).unwrap();
    linking::link(anna.shared(), parse_target(&invite.url).unwrap()).await.unwrap();

    let dir = anna.dir.path().to_path_buf();
    let TestDaemon { daemon, dir: tmp } = anna;
    daemon.shutdown().await;
    let anna = Daemon::start(Config {
        data_dir: dir,
        http_port: 0,
        network: Network::Local(lookup),
        running_dir: None,
        notifier: klopf::daemon::notices::Notifier::record(),
        run_timing: Default::default(),
        peer_lookup: Default::default(),
    })
    .await
    .unwrap();
    let c = anna.shared().store.contact(&ben.id().to_string()).unwrap().unwrap();
    assert_eq!((c.state, c.name.as_deref()), (ContactState::Accepted, Some("Ben")));
    anna.shutdown().await;
    drop(tmp);
}

#[tokio::test]
async fn a_knock_that_is_not_repeated_for_14_days_is_dropped() {
    let (ben, anna, _l) = pair("Ben", "Anna").await;
    let r = linking::link(anna.shared(), address(&ben)).await.unwrap();
    assert_eq!(r.outcome, LinkOutcome::Knocked);
    assert_eq!(state_of(&ben, &anna), Some(ContactState::PendingIn));

    // A fresh knock stays.
    assert_eq!(linking::drop_stale_knocks(ben.shared()).unwrap(), 0);
    assert_eq!(state_of(&ben, &anna), Some(ContactState::PendingIn));

    // As if 14 days passed without Anna knocking again.
    let later = linking::after(std::time::Duration::from_secs(60));
    assert_eq!(ben.shared().store.drop_stale_knocks(&later).unwrap(), 1);
    assert_eq!(state_of(&ben, &anna), None);
    assert_eq!(ben.shared().store.pending_knocks().unwrap(), 0);

    // If Anna does knock again, it is a new knock.
    linking::link(anna.shared(), address(&ben)).await.unwrap();
    assert_eq!(state_of(&ben, &anna), Some(ContactState::PendingIn));
}
