//! SPEC-UI, U6: notes and files in a conversation. The person is addressed as the contact
//! alone, `anna`; only a contact checked with a PIN may write to her. A note's file is
//! fetched only after "Get the file", or at once with "Get files from Ben without asking me". No
//! agent can write as the person.

mod common;

use common::*;
use iroh::address_lookup::memory::MemoryLookup;
use klopf::{
    daemon::messages::{self, SendError},
    http::text,
    proto::msg::now,
    store::{FetchState, GrantDirection, Message, PERSON},
};
use reqwest::{Method, StatusCode};
use serde_json::json;

struct World {
    ben: TestDaemon,
    anna: TestDaemon,
    _lookup: MemoryLookup,
    _base: tempfile::TempDir,
}

/// Ben and Anna, linked. `verified` says whether each has checked the other with a PIN.
async fn world(verified: bool) -> World {
    let (ben, anna, lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    if verified {
        ben.shared().store.set_verified(&anna.id().to_string(), &now()).unwrap();
        anna.shared().store.set_verified(&ben.id().to_string(), &now()).unwrap();
    }
    let base = tempfile::Builder::new().prefix("klopf-notes").tempdir().unwrap();
    World { ben, anna, _lookup: lookup, _base: base }
}

impl World {
    /// Ben shares a folder "receipts" with all of Anna's agents; it has one PDF.
    async fn ben_shares(&self) {
        klopf::daemon::agents::add(self.ben.shared(), "books", "Receipts").unwrap().unwrap();
        let root = self._base.path().canonicalize().unwrap().join("receipts");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("estimate.pdf"), b"%PDF-1.4\n% estimate\n%%EOF\n").unwrap();
        let body = json!({
            "contact": self.anna.id().to_string(), "agent": "books", "toAgent": "*", "label": "receipts",
            "path": root.to_string_lossy(), "expires": null,
        });
        let (status, created) = api(&self.ben, Method::POST, "/grants", Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let arrived = || !self.anna.shared().store.grants(GrantDirection::Received, None).unwrap().is_empty();
        assert!(eventually(5, arrived).await, "the share did not arrive");
    }
}

/// Writes a note in `from`'s conversation with `to`, as the browser does.
async fn write(from: &TestDaemon, to: &TestDaemon, words: &str, file: Option<&str>) -> String {
    let token = from.shared().token().to_owned();
    let mut fields = vec![("token", token.as_str()), ("text", words)];
    if let Some(f) = file {
        fields.push(("file", f));
    }
    let (status, body) = post_form(from, &format!("/contacts/{}/note", to.id()), &fields).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

/// The notes `d` received from `from`, oldest first.
fn received(d: &TestDaemon, from: &TestDaemon) -> Vec<Message> {
    d.shared()
        .store
        .person_notes(&from.id().to_string(), "")
        .unwrap()
        .into_iter()
        .filter(|m| m.direction.is_in())
        .collect()
}

fn sent_state(d: &TestDaemon, to: &TestDaemon) -> Option<String> {
    let notes = d.shared().store.person_notes(&to.id().to_string(), "").unwrap();
    notes.into_iter().rfind(|m| !m.direction.is_in()).map(|m| m.state)
}

#[tokio::test]
async fn the_person_writes_and_the_other_person_reads_it_in_the_conversation() {
    let w = world(true).await;
    let mine = write(&w.anna, &w.ben, "Hi Ben, the <b>receipts</b> are in.", None).await;
    assert!(mine.contains("bubble--note") && mine.contains("the &lt;b&gt;receipts&lt;/b&gt; are in."), "{mine}");
    assert!(mine.contains(r#"class="note""#), "the field stays under the stream");

    assert!(eventually(15, || received(&w.ben, &w.anna).len() == 1).await, "Ben's Klopf took the note");
    assert!(eventually(15, || sent_state(&w.anna, &w.ben).as_deref() == Some("done")).await);
    let m = &received(&w.ben, &w.anna)[0];
    assert_eq!(m.to_agent, PERSON);

    let (_, conv) = page(&w.ben, &format!("/contacts/{}", w.anna.id())).await;
    // The side list repeats her words as its last line: look in the conversation itself.
    let conv = conv.split(r#"id="main""#).nth(1).unwrap().to_owned();
    let words = conv.find("Hi Ben, the &lt;b&gt;receipts&lt;/b&gt; are in.").expect("Ben reads it, escaped");
    let who = conv.find(&text::they_wrote("Anna")).expect("under Anna's name");
    assert!(who < words, "the name first, then the words");
    assert!(!conv.contains("<b>receipts</b>"), "never as markup");

    // It is the person's, not an agent's: not in Activity, not unread, in no inbox.
    let (_, activity) = page(&w.ben, "/activity").await;
    let activity = activity.split(r#"id="main""#).nth(1).unwrap();
    assert!(!activity.contains("receipts"), "{activity}");
    let (_, status) = api(&w.ben, Method::GET, "/status", None).await;
    assert_eq!(status["unread"], 0, "{status}");
    let (code, _) = api(&w.ben, Method::GET, "/inbox?agent=_person&wait=0", None).await;
    assert_eq!(code, StatusCode::NOT_FOUND, "no agent reads the person's notes");

    // The side list shows her words as the last line.
    let (_, home) = page(&w.ben, "/").await;
    assert!(home.contains("Hi Ben, the &lt;b&gt;receipts&lt;/b&gt; are in."), "{home}");
}

#[tokio::test]
async fn a_web_address_in_a_note_is_a_link_and_the_note_stays_as_written() {
    let w = world(true).await;
    let words = "The plan: https://example.org/plan?a=1&b=2. See you!";
    let link = r#"<a class="in-text" href="https://example.org/plan?a=1&amp;b=2" target="_blank" rel="noopener noreferrer nofollow">https://example.org/plan?a=1&amp;b=2</a>"#;
    let mine = write(&w.anna, &w.ben, words, None).await;
    assert!(mine.contains(&format!("The plan: {link}. See you!")), "Anna sees the link too: {mine}");

    assert!(eventually(15, || received(&w.ben, &w.anna).len() == 1).await, "Ben's Klopf took the note");
    assert_eq!(received(&w.ben, &w.anna)[0].text, words, "what arrived is what she wrote");
    let (_, conv) = page(&w.ben, &format!("/contacts/{}", w.anna.id())).await;
    let conv = conv.split(r#"id="main""#).nth(1).unwrap();
    assert!(conv.contains(link), "{conv}");
    // The side list's last line stays text.
    let (_, home) = page(&w.ben, "/").await;
    let side = home.split(r#"id="main""#).next().unwrap();
    assert!(side.contains("https://example.org/plan") && !side.contains("in-text"), "{side}");
}

#[tokio::test]
async fn only_a_contact_checked_with_a_pin_may_write() {
    let w = world(false).await;
    // Without the check there is no field, only the way to the check.
    let (_, conv) = page(&w.anna, &format!("/contacts/{}", w.ben.id())).await;
    assert!(conv.contains(&klopf::http::html::esc(&text::note_needs_pin("Ben"))), "{conv}");
    assert!(!conv.contains(r#"id="note-text""#));

    // Anna checked Ben, but Ben has not checked Anna: Ben's Klopf does not take it.
    w.anna.shared().store.set_verified(&w.ben.id().to_string(), &now()).unwrap();
    write(&w.anna, &w.ben, "Hello?", None).await;
    assert!(eventually(15, || sent_state(&w.anna, &w.ben).as_deref() == Some("rejected")).await);
    assert!(received(&w.ben, &w.anna).is_empty());
    let (_, conv) = page(&w.anna, &format!("/contacts/{}", w.ben.id())).await;
    assert!(conv.contains(&klopf::http::html::esc(&text::note_refused("Ben", "not_found"))), "{conv}");

    // Checked, but locked: "Lock everything from Anna" holds for notes too.
    w.ben.shared().store.set_verified(&w.anna.id().to_string(), &now()).unwrap();
    w.ben.shared().store.set_locked(&w.anna.id().to_string(), true).unwrap();
    write(&w.anna, &w.ben, "Still there?", None).await;
    let refused = || {
        let notes = w.anna.shared().store.person_notes(&w.ben.id().to_string(), "").unwrap();
        notes.iter().filter(|m| m.state == "rejected").count() == 2
    };
    assert!(eventually(15, refused).await, "a locked contact's note is refused");
    assert!(received(&w.ben, &w.anna).is_empty());
}

#[tokio::test]
async fn an_agent_writes_to_the_person_as_the_contact_alone_but_never_as_the_person() {
    let w = world(true).await;
    klopf::daemon::agents::add(w.ben.shared(), "books", "").unwrap().unwrap();
    let m = messages::send(w.ben.shared(), "books", "anna", "Your estimate is ready.", None, None).unwrap().unwrap();
    assert_eq!(m.to_agent, PERSON);
    assert!(eventually(15, || received(&w.anna, &w.ben).len() == 1).await);
    let (_, conv) = page(&w.anna, &format!("/contacts/{}", w.ben.id())).await;
    assert!(conv.contains(&text::they_wrote("books")) && conv.contains("Your estimate is ready."), "{conv}");

    // `ben/_person` is no address, and no agent sends as the person, by any way in.
    let as_person = messages::send(w.ben.shared(), PERSON, "anna", "I am Ben.", None, None).unwrap();
    assert_eq!(as_person.unwrap_err(), SendError::NoSuchAgent);
    let spelled = messages::send(w.ben.shared(), "books", "anna/_person", "x", None, None).unwrap();
    assert_eq!(spelled.unwrap_err(), SendError::BadTarget);
    let body = json!({ "from": PERSON, "to": "anna", "text": "I am Ben." });
    let (code, _) = api(&w.ben, Method::POST, "/messages", Some(body)).await;
    assert!(code.is_client_error(), "{code}");
}

#[tokio::test]
async fn a_file_is_fetched_only_after_get_the_file() {
    let w = world(true).await;
    w.ben_shares().await;
    // The file must be in the share: anything else is refused before it leaves.
    let refused = write(&w.ben, &w.anna, "Wrong one", Some("receipts/missing.pdf")).await;
    assert!(refused.contains(text::NOTE_NOT_SENT) && refused.contains("Wrong one"), "the words stay in the field");

    write(&w.ben, &w.anna, "Your tax estimate for 2026 is ready.", Some("receipts/estimate.pdf")).await;
    assert!(eventually(15, || received(&w.anna, &w.ben).len() == 1).await);
    let seq = received(&w.anna, &w.ben)[0].seq;

    // Before the conversation is open, the new note with its file counts once: as the file
    // that waits, in the side list and in the title count alike.
    let (_, home) = page(&w.anna, "/").await;
    let once = format!(r#"<span class="badge" aria-label="{}">1</span>"#, text::side_badge(1));
    assert!(home.contains(&once), "{home}");
    let (_, status) = api(&w.anna, Method::GET, "/status", None).await;
    assert_eq!(status["notes"], 1, "{status}");

    let at = format!("/contacts/{}", w.ben.id());
    let (_, conv) = page(&w.anna, &at).await;
    assert!(conv.contains("estimate.pdf") && conv.contains(&text::decisions_wait_below(1)), "{conv}");
    let side = conv.split(r#"id="main""#).next().unwrap();
    let badge = format!(r#"<span class="badge" aria-label="{}">1</span>"#, text::side_badge(1));
    assert!(side.contains(&badge), "the side list counts the file that waits: {side}");
    let offer = conv.find(&klopf::http::html::esc(&text::file_offer("Ben", "estimate.pdf"))).expect("Klopf asks");
    let words = conv.find("Your tax estimate for 2026 is ready.").unwrap();
    assert!(words < offer, "the words, then Klopf's question");
    assert!(w.anna.shared().store.fetches(None, 50).unwrap().is_empty(), "nothing fetched by itself");

    let token = w.anna.shared().token().to_owned();
    let (status, html) =
        post_form(&w.anna, &format!("{at}/notes/{seq}/get"), &[("token", &token), ("back", &at)]).await;
    assert_eq!(status, StatusCode::OK);
    // The answer names the state it was made at, so the script sees a file that is here at once.
    let made_at: u64 =
        html.split(r#"data-live data-rev=""#).nth(1).and_then(|s| s.split('"').next()).unwrap().parse().unwrap();
    let done = || w.anna.shared().store.fetches(None, 50).unwrap().iter().any(|f| f.state == FetchState::Done);
    assert!(eventually(20, done).await, "the file arrived");
    let told = || html.contains(text::FILE_HERE) || w.anna.shared().rev() > made_at;
    assert!(eventually(5, told).await, "the end of the fetch reloads the conversation");
    let (_, conv) = page(&w.anna, &at).await;
    assert!(conv.contains(text::FILE_HERE) && conv.contains(text::SHOW_IN_FOLDER), "{conv}");
    assert!(conv.contains(&text::decisions_wait_below(0)) || conv.contains(text::NOTHING_WAITS));
    let placed = w.anna.shared().data_dir.join("Klopf");
    assert!(walk(&placed).iter().any(|p| p.ends_with("estimate.pdf")), "in Klopf's folder for fetched files");
}

/// "Get files from Ben without asking me": off at first, for messages from then on, with the same checks.
#[tokio::test]
async fn with_the_switch_a_file_comes_without_asking() {
    let w = world(true).await;
    w.ben_shares().await;
    let root = w._base.path().canonicalize().unwrap().join("receipts");
    std::fs::write(root.join("sum.py"), b"print(1)\n").unwrap();
    let (ben_id, at) = (w.ben.id().to_string(), format!("/contacts/{}", w.ben.id()));
    let token = w.anna.shared().token().to_owned();
    let esc = |t: String| klopf::http::html::esc(&t).to_string();
    let fetched = |n: usize| {
        let all = w.anna.shared().store.fetches(None, 50).unwrap();
        all.len() == n && all.iter().all(|f| f.state.is_final())
    };

    // One from before waits, and shows the way to the switch.
    write(&w.ben, &w.anna, "From before.", Some("receipts/estimate.pdf")).await;
    assert!(eventually(15, || received(&w.anna, &w.ben).len() == 1).await);
    let (_, conv) = page(&w.anna, &at).await;
    assert!(conv.contains(&format!(r#"href="{at}/sheet#files">{}"#, esc(text::always_get_files("Ben")))), "{conv}");
    let (_, sheet) = page(&w.anna, &format!("{at}/sheet")).await;
    assert!(sheet.contains(&esc(text::get_files_switch("Ben"))), "{sheet}");
    assert!(!sheet.contains("Klopf gets them without asking you"), "off at first: {sheet}");
    let (_, sheet) =
        post_form(&w.anna, &format!("{at}/get-files"), &[("token", &token), ("page", "sheet"), ("visible", "1")]).await;
    assert!(sheet.contains("Klopf gets them without asking you") && sheet.contains(text::SAVED), "{sheet}");
    assert!(w.anna.shared().store.contact(&ben_id).unwrap().unwrap().get_files);
    let (_, conv) = page(&w.anna, &at).await;
    assert!(conv.contains(&esc(text::file_still_waits("Ben", "estimate.pdf"))), "the one from before: {conv}");
    assert!(conv.contains(text::GET_THE_FILE), "{conv}");
    let seq = received(&w.anna, &w.ben)[0].seq;
    post_form(&w.anna, &format!("{at}/notes/{seq}/later"), &[("token", &token), ("back", &at)]).await;
    assert!(fetched(0));

    write(&w.ben, &w.anna, "The estimate.", Some("receipts/estimate.pdf")).await;
    assert!(eventually(20, || fetched(1)).await, "it came without a click");
    let (_, conv) = page(&w.anna, &at).await;
    assert!(conv.contains(text::FILE_HERE) && conv.contains(&esc(text::got_by_itself("Ben"))), "{conv}");
    assert!(!conv.contains(r#"pill--primary" name="label" value="Get the file""#), "nothing to decide: {conv}");
    assert!(walk(&w.anna.shared().data_dir.join("Klopf")).iter().any(|p| p.ends_with("estimate.pdf")));

    // Code is not accepted from Ben: the same refusal, and the way to change it.
    write(&w.ben, &w.anna, "The script.", Some("receipts/sum.py")).await;
    assert!(eventually(20, || fetched(2)).await);
    let (_, conv) = page(&w.anna, &at).await;
    assert!(conv.contains("You do not accept this type of file from Ben.") && conv.contains(text::TRY_AGAIN), "{conv}");
    assert!(!walk(&w.anna.shared().data_dir.join("Klopf")).iter().any(|p| p.ends_with("sum.py")));

    // Off again: Klopf asks.
    let (status, c) = api(&w.anna, Method::PATCH, &at, Some(json!({ "getFiles": false }))).await;
    assert_eq!((status, &c["getFiles"]), (StatusCode::OK, &json!(false)), "{c}");
    write(&w.ben, &w.anna, "Once more.", Some("receipts/estimate.pdf")).await;
    assert!(eventually(15, || received(&w.anna, &w.ben).len() == 4).await);
    let (_, conv) = page(&w.anna, &at).await;
    assert!(conv.contains(&esc(text::file_offer("Ben", "estimate.pdf"))), "{conv}");
    assert!(fetched(2));
}

/// The file of a message to an agent comes for that agent, and after "Pass on" if messages are held.
#[tokio::test]
async fn with_the_switch_an_agents_file_comes_when_its_message_does() {
    let w = world(false).await;
    w.ben_shares().await;
    for name in ["archive", "tax"] {
        klopf::daemon::agents::add(w.anna.shared(), name, "").unwrap().unwrap();
        w.anna.shared().store.set_visible(name, &w.ben.id().to_string(), true).unwrap();
    }
    let (anna, ben_id) = (w.anna.shared(), w.ben.id().to_string());
    anna.store.set_get_files(&ben_id, true).unwrap();
    anna.store.set_hold_incoming(&ben_id, true).unwrap();
    let file = json!({ "share": "receipts", "path": "estimate.pdf" });
    let m = json!({ "from": "books", "to": "anna/tax", "text": "Here", "ref": file });
    let (status, m) = api(&w.ben, Method::POST, "/messages", Some(m)).await;
    assert!(status.is_success(), "{m}");
    let held = || anna.store.held_incoming().unwrap();
    assert!(eventually(15, || held().len() == 1).await);
    assert!(anna.store.fetches(None, 50).unwrap().is_empty(), "held: nothing is fetched yet");
    assert!(messages::pass_held_incoming(anna, held()[0].seq).unwrap());
    let done = || anna.store.fetches(None, 50).unwrap().first().is_some_and(|f| f.state == FetchState::Done);
    assert!(eventually(20, done).await);
    // The receipt names the agent it is for, not just any.
    assert_eq!(anna.store.fetches(None, 50).unwrap()[0].own_agent, "tax");
}

/// A message can be here before the share it points into, and one contact cannot fill the line.
#[tokio::test]
async fn with_the_switch_klopf_looks_again_for_the_folder_but_not_for_everything() {
    use klopf::daemon::fetches;
    let w = world(true).await;
    let (anna, ben_id) = (w.anna.shared(), w.ben.id().to_string());
    anna.store.set_get_files(&ben_id, true).unwrap();
    let far = "2099-01-01T00:00:00Z";
    let arrives = |id: &str| {
        let file = Some(("receipts", "estimate.pdf"));
        anna.store.store_incoming_with_ref(&ben_id, id, PERSON, PERSON, "Here", None, false, file, far).unwrap();
        received(&w.anna, &w.ben).into_iter().map(|m| m.seq).max().unwrap()
    };
    let first = arrives("early");
    fetches::get_soon(anna, first);
    assert!(anna.store.fetches(None, 50).unwrap().is_empty());
    w.ben_shares().await;
    let done = || anna.store.fetches(None, 50).unwrap().iter().any(|f| f.state == FetchState::Done);
    assert!(eventually(20, done).await, "it looked again");

    let grant = anna.store.grants(GrantDirection::Received, None).unwrap().remove(0);
    for n in 0..20 {
        let f = anna.store.insert_fetch(&format!("f{n}"), &ben_id, "tax", &grant.id, "slow.pdf", far).unwrap();
        anna.store.retry_fetch(f.seq, FetchState::NeedsApproval, "2098-01-01T00:00:00Z", 9).unwrap();
    }
    let late = arrives("one too many");
    assert!(!fetches::get_by_itself(anna, late).unwrap());
    let (_, conv) = page(&w.anna, &format!("/contacts/{ben_id}")).await;
    assert!(conv.contains(text::GET_THE_FILE), "it waits for the person: {conv}");
}

#[tokio::test]
async fn a_refused_file_says_why_and_can_be_tried_again() {
    let w = world(true).await;
    w.ben_shares().await;
    let root = w._base.path().canonicalize().unwrap().join("receipts");
    std::fs::write(root.join("r1.pdf"), b"r\n").unwrap();
    std::fs::write(root.join("sum.py"), b"print(1)\n").unwrap();
    let at = format!("/contacts/{}", w.ben.id());
    let token = w.anna.shared().token().to_owned();
    let last = || w.anna.shared().store.fetches(None, 50).unwrap().into_iter().max_by_key(|f| f.seq);
    let ended =
        |n: usize| w.anna.shared().store.fetches(None, 50).unwrap().iter().filter(|f| f.state.is_final()).count() == n;
    let get = async |seq: i64| {
        let fields = [("token", token.as_str()), ("back", at.as_str())];
        post_form(&w.anna, &format!("{at}/notes/{seq}/get"), &fields).await
    };

    // Called a PDF, but it is none: the sentence says so, not that PDFs are not accepted.
    write(&w.ben, &w.anna, "The receipt.", Some("receipts/r1.pdf")).await;
    assert!(eventually(15, || received(&w.anna, &w.ben).len() == 1).await);
    let seq = received(&w.anna, &w.ben)[0].seq;
    get(seq).await;
    assert!(eventually(20, || ended(1)).await);
    let (_, conv) = page(&w.anna, &at).await;
    assert!(conv.contains("The file is not what its name says") && conv.contains(text::TRY_AGAIN), "{conv}");
    assert!(!conv.contains("You do not accept") && !conv.contains(text::CHANGE_TYPES), "{conv}");
    // Ben puts the real one there, and "Try again" gets it. After that there is nothing to get.
    std::fs::write(root.join("r1.pdf"), b"%PDF-1.4\n% r1\n%%EOF\n").unwrap();
    get(seq).await;
    assert!(eventually(20, || ended(2)).await);
    assert_eq!(last().unwrap().state, FetchState::Done);
    get(seq).await;
    assert_eq!(w.anna.shared().store.fetches(None, 50).unwrap().len(), 2, "a file that is here is not fetched again");

    // Code is off for a new contact: the way to switch it on is right there.
    write(&w.ben, &w.anna, "The script.", Some("receipts/sum.py")).await;
    assert!(eventually(15, || received(&w.anna, &w.ben).len() == 2).await);
    let seq = received(&w.anna, &w.ben).iter().map(|m| m.seq).max().unwrap();
    get(seq).await;
    assert!(eventually(20, || ended(3)).await);
    let (_, conv) = page(&w.anna, &at).await;
    assert!(conv.contains("You do not accept this type of file from Ben."), "{conv}");
    assert!(conv.contains(&format!(r#"href="{at}/sheet#files">{}"#, text::CHANGE_TYPES)), "{conv}");
}

#[tokio::test]
async fn not_now_leaves_the_file_where_it_is() {
    let w = world(true).await;
    w.ben_shares().await;
    write(&w.ben, &w.anna, "Later is fine.", Some("receipts/estimate.pdf")).await;
    assert!(eventually(15, || received(&w.anna, &w.ben).len() == 1).await);
    let seq = received(&w.anna, &w.ben)[0].seq;
    let at = format!("/contacts/{}", w.ben.id());
    let token = w.anna.shared().token().to_owned();
    let (_, conv) = post_form(&w.anna, &format!("{at}/notes/{seq}/later"), &[("token", &token), ("back", &at)]).await;
    assert!(conv.contains(&klopf::http::html::esc(&text::file_later("Ben"))), "{conv}");
    assert!(conv.contains(text::NOTHING_WAITS), "it no longer waits");
    assert!(conv.contains(&format!("{at}/notes/{seq}/get")), "the file can still be fetched");
    assert!(w.anna.shared().store.fetches(None, 50).unwrap().is_empty());
}

#[tokio::test]
async fn the_paper_clip_lists_only_what_is_shared_with_the_contact() {
    let w = world(true).await;
    let at = format!("/contacts/{}/folders?mode=point", w.anna.id());
    let (_, none) = page(&w.ben, &at).await;
    assert!(none.contains(&klopf::http::html::esc(&text::point_title("Anna"))), "{none}");
    assert!(none.contains("folders?mode=share&amp;back=point"), "{none}");

    w.ben_shares().await;
    let grant = w.ben.shared().store.grants(GrantDirection::Given, None).unwrap().remove(0);
    // The same window, at the first folder, each file to choose; nothing to stop or to ask for.
    let (_, list) = page(&w.ben, &at).await;
    assert!(list.contains("estimate.pdf") && list.contains("modal fm"), "{list}");
    assert!(list.contains("?attach=receipts/estimate.pdf#note"), "{list}");
    assert!(!list.contains("fm__remove") && !list.contains("mode=ask"), "{list}");
    // A path out of the folder stays at its top.
    let (_, out) = page(&w.ben, &format!("{at}&f=mine:{}&dir=../..", grant.id)).await;
    assert!(out.contains("estimate.pdf") && !out.contains("fm__entry--up"), "{out}");

    let (_, conv) = page(&w.ben, &format!("/contacts/{}?attach=receipts/estimate.pdf", w.anna.id())).await;
    assert!(conv.contains(r#"name="file" value="receipts/estimate.pdf""#), "{conv}");
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = vec![];
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() { out.extend(walk(&p)) } else { out.push(p) }
    }
    out
}

#[tokio::test]
async fn a_folder_name_two_agents_share_cannot_be_pointed_to() {
    let w = world(true).await;
    w.ben_shares().await;
    // A second agent of Ben's shares another folder under the same name with Anna.
    klopf::daemon::agents::add(w.ben.shared(), "files", "").unwrap().unwrap();
    let other = w._base.path().canonicalize().unwrap().join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("estimate.pdf"), b"%PDF-1.4\n% other\n%%EOF\n").unwrap();
    let body = json!({
        "contact": w.anna.id().to_string(), "agent": "files", "toAgent": "*", "label": "receipts",
        "path": other.to_string_lossy(), "expires": null,
    });
    let (status, created) = api(&w.ben, Method::POST, "/grants", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");

    let refused = write(&w.ben, &w.anna, "Which one?", Some("receipts/estimate.pdf")).await;
    let sentence = klopf::http::html::esc(&SendError::SameName.to_string());
    assert!(refused.contains(&sentence), "{refused}");
    assert!(w.ben.shared().store.person_notes(&w.anna.id().to_string(), "").unwrap().is_empty(), "nothing left");

    let (_, clip) = page(&w.ben, &format!("/contacts/{}/folders?mode=point", w.anna.id())).await;
    assert!(clip.contains(&klopf::http::html::esc(&text::point_same_name("receipts"))), "{clip}");
    assert!(!clip.contains("f=mine:") && !clip.contains("?attach="), "neither folder is offered: {clip}");
}

#[tokio::test]
async fn a_new_note_is_told_and_counted_until_the_conversation_is_open() {
    let w = world(true).await;
    // "Tell me when something waits for me" is on.
    let token = w.anna.shared().token().to_owned();
    post_form(&w.anna, "/settings/notify-waiting", &[("token", &token), ("notify_waiting", "1")]).await;
    write(&w.ben, &w.anna, "Are you there?", None).await;
    assert!(eventually(15, || received(&w.anna, &w.ben).len() == 1).await);

    // A notice with a fixed sentence, never the note's words.
    let told = || {
        w.anna
            .shared()
            .notices
            .recorded()
            .iter()
            .any(|c| c.last().is_some_and(|s| s == &text::notice_note("Ben", false)))
    };
    assert!(eventually(10, told).await, "{:?}", w.anna.shared().notices.recorded());
    assert!(w.anna.shared().notices.recorded().iter().all(|c| !c.concat().contains("Are you there")));

    // Counted on Klopf's page and in the status, until Ben's conversation is shown.
    let (_, home) = page(&w.anna, "/").await;
    let badge = format!(r#"<span class="badge" aria-label="{}">1</span>"#, text::side_badge_with_notes(0, 1));
    assert!(home.contains(&badge), "{home}");
    let (_, status) = api(&w.anna, Method::GET, "/status", None).await;
    assert_eq!(status["notes"], 1, "{status}");

    page(&w.anna, &format!("/contacts/{}", w.ben.id())).await;
    let (_, home) = page(&w.anna, "/").await;
    assert!(!home.contains(&badge), "seen once the conversation was open");
    let (_, status) = api(&w.anna, Method::GET, "/status", None).await;
    assert_eq!(status["notes"], 0, "{status}");
}

/// Ben's agent `books`, shown to Anna, and Anna's Klopf knowing so.
async fn ben_shows_books(w: &World) {
    klopf::daemon::agents::add(w.ben.shared(), "books", "Receipts").unwrap().unwrap();
    w.ben.shared().store.set_visible("books", &w.anna.id().to_string(), true).unwrap();
    klopf::daemon::agents::fetch(w.anna.shared(), w.ben.id()).await.unwrap();
}

/// Writes a note to Ben's agent `to`, as the browser does.
async fn write_to(w: &World, to: &str, words: &str, file: Option<&str>) -> String {
    let token = w.anna.shared().token().to_owned();
    let mut fields = vec![("token", token.as_str()), ("text", words), ("to", to)];
    if let Some(f) = file {
        fields.push(("file", f));
    }
    let (status, body) = post_form(&w.anna, &format!("/contacts/{}/note", w.ben.id()), &fields).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

#[tokio::test]
async fn the_person_writes_to_a_contacts_agent_and_reads_its_answer() {
    let w = world(true).await;
    let at = format!("/contacts/{}", w.ben.id());
    // Ben shows Anna no agent: the field is for Ben alone.
    klopf::daemon::agents::fetch(w.anna.shared(), w.ben.id()).await.unwrap();
    let (_, conv) = page(&w.anna, &at).await;
    assert!(!conv.contains(r#"name="to""#) && conv.contains(&text::write_note("Ben")), "{conv}");

    ben_shows_books(&w).await;
    let (_, conv) = page(&w.anna, &at).await;
    let to_books = klopf::http::html::esc(&text::to_agent_of("books", "Ben")).to_string();
    assert!(conv.contains(r#"<option value="" selected>To Ben</option>"#), "Ben first: {conv}");
    assert!(conv.contains(&format!(r#"<option value="books">{to_books}</option>"#)), "{conv}");

    let sent = write_to(&w, "books", "How many <b>receipts</b>?", None).await;
    assert!(sent.contains(&format!(r#"<p class="note-to">{to_books}</p>"#)), "{sent}");
    assert!(sent.contains(&format!(r#"<option value="books" selected>{to_books}"#)), "the next one goes there too");

    // It is in the agent's inbox, from the contact alone, and in no note of Ben's.
    let inbox = async || api(&w.ben, Method::GET, "/inbox?agent=books&wait=15", None).await.1;
    let first = inbox().await[0].clone();
    assert_eq!((&first["from"], &first["text"]), (&json!("anna"), &json!("How many <b>receipts</b>?")), "{first}");
    assert_eq!(first["replyTo"], json!(null));
    assert!(received(&w.ben, &w.anna).is_empty());

    // The agent answers as its skill says: to `from`, with the ID as the reply.
    let id = first["id"].as_str().unwrap();
    messages::send(w.ben.shared(), "books", "anna", "12 receipts.", Some(id), None).unwrap().unwrap();
    assert!(eventually(15, || received(&w.anna, &w.ben).len() == 1).await, "an answer is a note, not work");
    let (_, status) = api(&w.anna, Method::GET, "/status", None).await;
    assert_eq!(status["notes"], 1, "it counts until Anna opens the conversation: {status}");
    let (_, conv) = page(&w.anna, &at).await;
    let conv = conv.split(r#"id="main""#).nth(1).unwrap().to_owned();
    let asked = conv.find("How many &lt;b&gt;receipts&lt;/b&gt;?").unwrap();
    let answered = conv.find("12 receipts.").unwrap();
    assert!(asked < answered && conv.contains(&text::they_wrote("books")), "{conv}");
    let answer = format!(r#"href="{at}?to=books#note" data-answer="books">{}"#, text::answer_agent("books"));
    assert!(conv.contains(&answer), "{conv}");

    // "Answer books" chooses it, and what Anna writes then names what it answers.
    let (_, conv) = page(&w.anna, &format!("{at}?to=books")).await;
    assert!(conv.contains(&format!(r#"<option value="books" selected>{to_books}"#)), "{conv}");
    assert!(!conv.contains("data-answer"), "the field writes to it already: no button that changes nothing");
    write_to(&w, "books", "Thanks.", None).await;
    let second = inbox().await[0].clone();
    assert_eq!(second["text"], json!("Thanks."));
    assert_eq!(second["replyTo"], json!(received(&w.anna, &w.ben)[0].id), "{second}");
}

#[tokio::test]
async fn a_note_reaches_only_an_agent_the_contact_shows() {
    let w = world(true).await;
    ben_shows_books(&w).await;
    // Hidden again: Ben's Klopf refuses it, and the conversation says why.
    w.ben.shared().store.set_visible("books", &w.anna.id().to_string(), false).unwrap();
    write_to(&w, "books", "Still there?", None).await;
    assert!(eventually(15, || sent_state(&w.anna, &w.ben).as_deref() == Some("rejected")).await);
    let (_, conv) = page(&w.anna, &format!("/contacts/{}", w.ben.id())).await;
    let why = klopf::http::html::esc(&text::note_to_agent_refused("Ben", "books", "not_found")).to_string();
    assert!(conv.contains(&why), "{conv}");

    // Klopf's own agents and what is no agent name take no notes; the words stay.
    let before = w.anna.shared().store.count_messages().unwrap();
    for to in ["tasks", "diagnose", "_person", "No Agent", "a/b"] {
        let back = write_to(&w, to, "Keep these words", None).await;
        assert!(back.contains(text::NOTE_NOT_SENT) && back.contains("Keep these words"), "{to}: {back}");
    }
    assert_eq!(w.anna.shared().store.count_messages().unwrap(), before);
    // Ben lets Anna propose tasks: his `tasks` is shown to her, and still no receiver.
    w.ben.shared().store.set_visible("books", &w.anna.id().to_string(), true).unwrap();
    let anna = w.ben.shared().store.contact(&w.anna.id().to_string()).unwrap().unwrap();
    klopf::daemon::tasks::set_may_propose(w.ben.shared(), &anna, true).unwrap().unwrap();
    let list = klopf::daemon::agents::fetch(w.anna.shared(), w.ben.id()).await.unwrap();
    assert!(list.iter().any(|a| a.name == "tasks"), "{list:?}");
    let (_, conv) = page(&w.anna, &format!("/contacts/{}", w.ben.id())).await;
    assert!(conv.contains(r#"<option value="books""#) && !conv.contains(r#"<option value="tasks""#), "{conv}");
}

#[tokio::test]
async fn an_agent_is_pointed_only_to_a_file_it_can_open() {
    let w = world(true).await;
    ben_shows_books(&w).await;
    let root = w._base.path().canonicalize().unwrap().join("plans");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("plan.pdf"), b"%PDF-1.4\n% plan\n%%EOF\n").unwrap();
    klopf::daemon::agents::add(w.anna.shared(), "tax", "").unwrap().unwrap();
    let share = async |agent: &str, label: &str| {
        let body = json!({
            "contact": w.ben.id().to_string(), "agent": agent, "toAgent": "*", "label": label,
            "path": root.to_string_lossy(), "expires": null,
        });
        let (status, created) = api(&w.anna, Method::POST, "/grants", Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
    };
    // Shared through Anna's agent: `books` would look for it at `anna` and find nothing.
    share("tax", "taxes").await;
    let refused = write_to(&w, "books", "Look at this", Some("taxes/plan.pdf")).await;
    let why = klopf::http::html::esc(&SendError::NotForAgent.to_string()).to_string();
    assert!(refused.contains(&why) && refused.contains("Look at this"), "{refused}");

    // Shared by Anna in person: the agent gets the note, and the file through what it names.
    share(PERSON, "plans").await;
    let known =
        || w.ben.shared().store.grants(GrantDirection::Received, None).unwrap().iter().any(|g| g.label == "plans");
    assert!(eventually(10, known).await);
    write_to(&w, "books", "Look at this", Some("plans/plan.pdf")).await;
    let (_, inbox) = api(&w.ben, Method::GET, "/inbox?agent=books&wait=15", None).await;
    let to_file = &inbox[0]["ref"];
    assert_eq!(to_file, &json!({ "from": "anna", "share": "plans", "path": "plan.pdf" }), "{inbox}");
    let body = json!({ "agent": "books", "from": to_file["from"], "share": "plans", "path": "plan.pdf" });
    let (status, fetch) = api(&w.ben, Method::POST, "/fetches", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{fetch}");
    assert!(std::path::Path::new(fetch["path"].as_str().unwrap()).is_file(), "{fetch}");
}
