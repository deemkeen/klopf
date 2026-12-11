//! M3: agents, visibility and `agents.list`. A hidden agent never appears to a contact,
//! through any path.

mod common;

use common::*;
use klopf::{
    daemon::agents::{self, FetchError},
    http::text,
    proto::{
        frame::read_frame,
        msg::{AgentsList, ErrorCode, Hello, Msg, decode, encode},
    },
    store::ALL,
};
use reqwest::{Method, StatusCode};
use serde_json::json;

async fn linked(a: &str, b: &str) -> (TestDaemon, TestDaemon, iroh::address_lookup::memory::MemoryLookup) {
    let (x, y, lookup) = start_pair().await;
    set_up(&x, a, "Office Mac");
    set_up(&y, b, "Office laptop");
    link_by_invite(&x, &y).await;
    (x, y, lookup)
}

/// What `viewer` sees of `owner`'s agents, asked over the network.
async fn seen(viewer: &TestDaemon, owner: &TestDaemon) -> Vec<String> {
    agents::fetch(viewer.shared(), owner.id()).await.unwrap().into_iter().map(|a| a.name).collect()
}

#[tokio::test]
async fn hidden_agent_is_absent_from_the_list_the_contact_sees() {
    let (ben, anna, _l) = linked("Ben", "Anna").await;
    let anna_id = anna.id().to_string();
    agents::add(ben.shared(), "books", "Bookkeeping questions").unwrap().unwrap();
    agents::add(ben.shared(), "secret", "Never shown").unwrap().unwrap();

    // New agents are hidden.
    assert!(seen(&anna, &ben).await.is_empty());

    agents::set_visible(ben.shared(), "books", &anna_id, true).unwrap();
    let list = agents::fetch(anna.shared(), ben.id()).await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, "books");
    assert_eq!(list[0].description, "Bookkeeping questions");

    // The same through the API and the web UI on Anna's side.
    let ben_id = ben.id().to_string();
    let (status, body) = api(&anna, Method::GET, &format!("/contacts/{}/agents", &ben_id[..8]), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!([{ "name": "books", "description": "Bookkeeping questions" }]));
    let (_, html) = post_form(&anna, &format!("/contacts/{ben_id}/refresh"), &[("token", &api_token(&anna))]).await;
    assert!(html.contains("Bookkeeping questions"));
    assert!(!html.contains("secret") && !html.contains("Never shown"), "a hidden agent never reaches the page");

    // Hidden again: gone.
    agents::set_visible(ben.shared(), "books", &anna_id, false).unwrap();
    assert!(seen(&anna, &ben).await.is_empty());
    let (_, body) = api(&anna, Method::GET, &format!("/contacts/{ben_id}/agents"), None).await;
    assert_eq!(body, json!([]));
}

#[tokio::test]
async fn visible_to_all_and_to_one_contact() {
    let (ben, anna, lookup) = linked("Ben", "Anna").await;
    let carl = start(&lookup).await;
    set_up(&carl, "Carl", "Desk");
    link_by_invite(&ben, &carl).await;

    agents::add(ben.shared(), "books", "").unwrap().unwrap();
    agents::add(ben.shared(), "tax", "").unwrap().unwrap();
    agents::add(ben.shared(), "zzz", "").unwrap().unwrap();
    agents::set_visible(ben.shared(), "books", &anna.id().to_string(), true).unwrap();
    agents::set_visibility(ben.shared(), "tax", &[ALL.into()]).unwrap();

    assert_eq!(seen(&anna, &ben).await, ["books", "tax"]);
    assert_eq!(seen(&carl, &ben).await, ["tax"]);
    // Visibility is one-way: Ben sees nothing of Anna's.
    assert!(seen(&ben, &anna).await.is_empty());
    carl.shutdown().await;
}

#[tokio::test]
async fn a_device_that_is_not_a_contact_gets_unknown_contact() {
    let (ben, _anna, lookup) = linked("Ben", "Anna").await;
    agents::add(ben.shared(), "tax", "").unwrap().unwrap();
    agents::set_visibility(ben.shared(), "tax", &[ALL.into()]).unwrap();

    // A stranger asks directly, even though `tax` is visible to all contacts.
    let ep = raw_endpoint(&lookup).await;
    let conn = raw_connect(&ep, ben.id()).await;
    let hello = raw_exchange(&conn, &framed(&encode(&Msg::Hello(Hello::request())))).await;
    assert!(matches!(hello, Some(Msg::Hello(_))));
    let answer = raw_exchange(&conn, &framed(&encode(&Msg::AgentsList(AgentsList {})))).await;
    let Some(Msg::Error(e)) = answer else { panic!("expected an error, got {answer:?}") };
    assert_eq!(e.code, ErrorCode::UnknownContact);
    assert!(!e.now.is_empty(), "every response carries now");

    // A knocker who has not been let in is no different.
    let carl = start(&lookup).await;
    set_up(&carl, "Carl", "Desk");
    let r = klopf::daemon::linking::link(
        carl.shared(),
        klopf::proto::link::parse_target(&klopf::proto::link::address_text(ben.id())).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(r.outcome, klopf::daemon::linking::LinkOutcome::Knocked);
    // Carl's own side refuses to ask a device that is not an accepted contact.
    assert!(matches!(agents::fetch(carl.shared(), ben.id()).await, Err(FetchError::NotAContact)));
    // And asked anyway, Ben refuses.
    let conn = carl.shared().endpoint.connect(ben.id(), klopf::proto::ALPN).await.unwrap();
    raw_exchange(&conn, &framed(&encode(&Msg::Hello(Hello::request())))).await;
    let Some(Msg::Error(e)) = raw_exchange(&conn, &framed(&encode(&Msg::AgentsList(AgentsList {})))).await else {
        panic!()
    };
    assert_eq!(e.code, ErrorCode::UnknownContact);
    carl.shutdown().await;
}

#[tokio::test]
async fn agents_answer_is_never_a_request() {
    let (ben, anna, _l) = linked("Ben", "Anna").await;
    let conn = anna.shared().endpoint.connect(ben.id(), klopf::proto::ALPN).await.unwrap();
    raw_exchange(&conn, &framed(&encode(&Msg::Hello(Hello::request())))).await;
    let body = br#"{"v":1,"type":"agents","now":"x","agents":[]}"#;
    let Some(Msg::Error(e)) = raw_exchange(&conn, &framed(body)).await else { panic!() };
    assert_eq!(e.code, ErrorCode::BadRequest);
    // And the raw answer to agents.list is a single frame that decodes.
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    klopf::proto::frame::write_frame(&mut send, &encode(&Msg::AgentsList(AgentsList {}))).await.unwrap();
    send.finish().unwrap();
    let Msg::Agents(a) = decode(&read_frame(&mut recv).await.unwrap()).unwrap() else { panic!() };
    assert!(a.agents.is_empty());
}

#[tokio::test]
async fn removing_a_contact_forgets_what_it_could_see() {
    let (ben, anna, _l) = linked("Ben", "Anna").await;
    let anna_id = anna.id().to_string();
    agents::add(ben.shared(), "books", "").unwrap().unwrap();
    agents::set_visible(ben.shared(), "books", &anna_id, true).unwrap();
    assert_eq!(seen(&anna, &ben).await, ["books"]);

    ben.shared().store.delete_contact(&anna_id).unwrap();
    link_by_invite(&ben, &anna).await;
    assert!(seen(&anna, &ben).await.is_empty(), "a new link starts with everything hidden");
}

#[tokio::test]
async fn deleted_agent_is_gone_and_its_name_starts_hidden() {
    let (ben, anna, _l) = linked("Ben", "Anna").await;
    agents::add(ben.shared(), "books", "").unwrap().unwrap();
    agents::set_visibility(ben.shared(), "books", &[ALL.into()]).unwrap();
    assert_eq!(seen(&anna, &ben).await, ["books"]);
    assert!(agents::delete(ben.shared(), "books").unwrap());
    assert!(seen(&anna, &ben).await.is_empty());
    agents::add(ben.shared(), "books", "").unwrap().unwrap();
    assert!(seen(&anna, &ben).await.is_empty());
}

#[tokio::test]
async fn unreachable_contact() {
    let (ben, anna, _l) = linked("Ben", "Anna").await;
    let ben_id = ben.id().to_string();
    ben.shutdown().await;
    let (status, body) = api(&anna, Method::GET, &format!("/contacts/{ben_id}/agents"), None).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(body["error"], "Ben's computer is not reachable right now.");
}

// ---------- local API ----------

#[tokio::test]
async fn api_manages_agents() {
    let (ben, anna, lookup) = linked("Ben", "Anna").await;

    let (status, body) =
        api(&ben, Method::POST, "/agents", Some(json!({ "name": "books", "description": "Bookkeeping" }))).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body["name"], "books");
    assert_eq!(body["visibleTo"], json!([]), "new agents are hidden");

    let (status, _) = api(&ben, Method::POST, "/agents", Some(json!({ "name": "books" }))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    for bad in ["Books", "-x", "a b", "<b>", &"a".repeat(33)] {
        let (status, _) = api(&ben, Method::POST, "/agents", Some(json!({ "name": bad }))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    }

    // Contacts by name, nickname or ID prefix; `*` for all.
    let (status, body) =
        api(&ben, Method::PUT, "/agents/books/visibility", Some(json!({ "contacts": ["Anna"] }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["visibleTo"], json!([anna.id().to_string()]));
    assert_eq!(seen(&anna, &ben).await, ["books"]);

    let (_, body) = api(&ben, Method::PUT, "/agents/books/visibility", Some(json!({ "contacts": ["*"] }))).await;
    assert_eq!(body["visibleTo"], json!(["*"]));

    let (status, body) =
        api(&ben, Method::PUT, "/agents/books/visibility", Some(json!({ "contacts": ["nobody"] }))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"], text::NO_SUCH_CONTACT);
    let (_, body) = api(&ben, Method::GET, "/agents", None).await;
    assert_eq!(body[0]["visibleTo"], json!(["*"]), "a failed PUT changes nothing");

    // Only linked contacts: a knocker cannot be shown anything.
    let carl = start(&lookup).await;
    set_up(&carl, "Carl", "Desk");
    klopf::daemon::linking::link(
        carl.shared(),
        klopf::proto::link::parse_target(&klopf::proto::link::address_text(ben.id())).unwrap(),
    )
    .await
    .unwrap();
    let (status, body) =
        api(&ben, Method::PUT, "/agents/books/visibility", Some(json!({ "contacts": ["Carl"] }))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"], text::ONLY_LINKED);

    let (status, _) = api(&ben, Method::PUT, "/agents/nope/visibility", Some(json!({ "contacts": [] }))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = api(&ben, Method::DELETE, "/agents/books", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = api(&ben, Method::DELETE, "/agents/books", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, body) = api(&ben, Method::GET, "/agents", None).await;
    assert_eq!(body, json!([]));
    carl.shutdown().await;
}

// ---------- web UI ----------

#[tokio::test]
async fn agents_page_add_switch_and_delete() {
    let (ben, anna, _l) = linked("Ben", "Anna").await;
    let t = api_token(&ben);
    let anna_id = anna.id().to_string();

    let (_, html) = page(&ben, "/agents").await;
    assert!(html.contains(text::NO_AGENTS));
    assert!(html.contains("klopf mcp --agent &lt;name&gt;"));

    // A bad name keeps what was typed and says why.
    let (_, html) = post_form(&ben, "/agents/add", &[("token", &t), ("name", "Books!"), ("description", "x")]).await;
    assert!(html.contains("feedback bad"));
    assert!(html.contains(r#"value="Books!""#));

    let (_, html) =
        post_form(&ben, "/agents/add", &[("token", &t), ("name", "books"), ("description", "Bookkeeping")]).await;
    assert!(html.contains(&text::agent_added("books")));
    assert!(html.contains("Visible to nobody"));
    assert!(html.contains(r#""args": ["#) || html.contains("&quot;args&quot;"), "the MCP configuration");
    assert!(html.contains("mcp"));
    assert!(html.contains("--port"), "the test daemon runs on another port, so the commands name it");

    // The switch for Anna.
    let action = "/agents/books/visibility";
    let (_, html) = post_form(&ben, action, &[("token", &t), ("contact", &anna_id), ("visible", "1")]).await;
    assert!(html.contains("Visible to Anna"));
    assert!(html.contains(text::SAVED));
    assert_eq!(seen(&anna, &ben).await, ["books"]);

    // All contacts, then off again: hidden from everyone.
    let (_, html) = post_form(&ben, action, &[("token", &t), ("contact", "*"), ("visible", "1")]).await;
    assert!(html.contains("Visible to everyone"));
    let (_, html) = post_form(&ben, action, &[("token", &t), ("contact", "*")]).await;
    assert!(html.contains("Visible to nobody"));
    assert!(seen(&anna, &ben).await.is_empty());

    // A switch without the token changes nothing.
    let (status, _) = post_form(&ben, action, &[("contact", &anna_id), ("visible", "1")]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(seen(&anna, &ben).await.is_empty());

    // The Contacts page counts what Anna sees.
    post_form(&ben, action, &[("token", &t), ("contact", &anna_id), ("visible", "1")]).await;
    let (_, html) = page(&ben, "/contacts").await;
    assert!(html.contains("Sees 1 of your agents"));

    // Delete asks once.
    let (_, html) = post_form(&ben, "/agents/books/delete", &[("token", &t), ("step", "ask")]).await;
    assert!(html.contains(&klopf::http::html::esc(&text::ask_delete_agent("books"))));
    assert!(ben.shared().store.agent("books").unwrap().is_some());
    let (_, html) = post_form(&ben, "/agents/books/delete", &[("token", &t), ("step", "do")]).await;
    assert!(html.contains(&text::agent_deleted("books")));
    assert!(ben.shared().store.agent("books").unwrap().is_none());
}

#[tokio::test]
async fn contact_page_switches_and_what_they_show() {
    let (ben, anna, _l) = linked("Ben", "Anna").await;
    let t = api_token(&ben);
    let anna_id = anna.id().to_string();
    agents::add(ben.shared(), "books", "").unwrap().unwrap();

    let (_, html) = page(&ben, &format!("/contacts/{anna_id}/advanced")).await;
    assert!(html.contains("What Anna sees"));
    assert!(html.contains("What Anna shows you"));
    assert!(
        html.contains(r#"id="what-they-show""#) && !html.contains("data-loaded"),
        "the script asks, the page does not wait"
    );

    let (_, html) = post_form(
        &ben,
        "/agents/books/visibility",
        &[("token", &t), ("contact", &anna_id), ("visible", "1"), ("back", "contact")],
    )
    .await;
    assert!(html.contains("What Anna sees"), "the answer is the contact page");
    assert!(html.contains(text::SAVED));
    assert_eq!(seen(&anna, &ben).await, ["books"]);

    // Anna shows nothing yet.
    let (_, html) = post_form(&ben, &format!("/contacts/{anna_id}/refresh"), &[("token", &t)]).await;
    assert!(html.contains(&text::shows_nothing("Anna")));
}

#[tokio::test]
async fn descriptions_from_another_device_are_escaped() {
    let (ben, anna, _l) = linked("Ben", "Anna").await;
    let evil = r#"<img src=x onerror="alert(1)">"#;
    agents::add(ben.shared(), "books", evil).unwrap().unwrap();
    agents::set_visibility(ben.shared(), "books", &[ALL.into()]).unwrap();
    let ben_id = ben.id().to_string();
    let (_, html) = post_form(&anna, &format!("/contacts/{ben_id}/refresh"), &[("token", &api_token(&anna))]).await;
    assert!(!html.contains(evil));
    assert!(html.contains("&lt;img src=x onerror=&quot;alert(1)&quot;&gt;"));
    // And on the owner's own Agents page.
    let (_, html) = page(&ben, "/agents").await;
    assert!(!html.contains(evil));
}

#[tokio::test]
async fn linking_again_after_the_other_side_removed_us() {
    let (ben, anna, _l) = linked("Ben", "Anna").await;
    let anna_id = anna.id().to_string();
    // Ben removes Anna. Anna does not know.
    ben.shared().store.delete_contact(&anna_id).unwrap();
    assert!(matches!(
        agents::fetch(anna.shared(), ben.id()).await,
        Err(FetchError::Rejected(ErrorCode::UnknownContact))
    ));

    // By address: Anna learns that she is knocking now, and Ben sees her knock.
    let r = klopf::daemon::linking::link(
        anna.shared(),
        klopf::proto::link::parse_target(&klopf::proto::link::address_text(ben.id())).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(r.outcome, klopf::daemon::linking::LinkOutcome::Knocked);
    assert_eq!(state_of(&anna, &ben), Some(klopf::store::ContactState::PendingOut));
    assert_eq!(state_of(&ben, &anna), Some(klopf::store::ContactState::PendingIn));

    // A new invite from Ben links both sides again.
    link_by_invite(&ben, &anna).await;
    assert_eq!(state_of(&ben, &anna), Some(klopf::store::ContactState::Accepted));
    assert_eq!(state_of(&anna, &ben), Some(klopf::store::ContactState::Accepted));
}
