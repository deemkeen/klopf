//! SPEC-STATUS: the sender of a message that started an agent's command hears that it is worked
//! on, that the run ended without an answer, or that it stopped early. Anna's `review` runs the
//! command, Ben's `dev` asks. A "minute" of the time limit is one second.

mod common;

use std::{path::Path, time::Duration};

use common::*;
use iroh::endpoint::Connection;
use klopf::{
    daemon::{agents, messages, progress, runner::Timing},
    http::text,
    proto::{
        ALPN,
        msg::{ErrorCode, Hello, Msg, Progress, encode, now},
    },
    store::{ALL, Progressed, Run, Store},
};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

struct World {
    ben: TestDaemon,
    anna: TestDaemon,
    work: tempfile::TempDir,
}

fn timing() -> Timing {
    let ms = Duration::from_millis;
    Timing { wait: ms(200), minute: Duration::from_secs(1), tell: ms(300) }
}

async fn world_with(timing: Timing) -> World {
    let lookup = Default::default();
    let ben = start(&lookup).await;
    let anna = start_timed(&lookup, timing).await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    for (d, name) in [(&ben, "dev"), (&anna, "review")] {
        agents::add(d.shared(), name, "").unwrap().unwrap();
        agents::set_visibility(d.shared(), name, &[ALL.into()]).unwrap();
    }
    anna.shared().store.set_verified(&ben.id().to_string(), &now()).unwrap();
    World { ben, anna, work: tempfile::tempdir().unwrap() }
}

async fn world() -> World {
    world_with(timing()).await
}

async fn on_message(anna: &TestDaemon, body: Value) -> Value {
    let (status, a) = api(anna, Method::PUT, "/agents/review/on-message", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{a}");
    a
}

impl World {
    /// `review` runs `/bin/sh -c <script>` for at most `seconds`, started by Ben.
    async fn command(&self, script: &str, seconds: u32) {
        self.program(&["/bin/sh", "-c", script], self.work.path(), seconds).await;
    }

    async fn program(&self, command: &[&str], cwd: &Path, seconds: u32) {
        let body = json!({
            "level": "command", "command": command, "cwd": cwd.to_str().unwrap(),
            "triggers": { "own": true, "contacts": [self.ben.id().to_string()] }, "runMinutes": seconds,
        });
        let a = on_message(&self.anna, body).await;
        assert_eq!(a["onMessage"]["tellProgress"], true, "on with the first command: {a}");
    }

    fn ask(&self, text: &str) -> String {
        messages::send(self.ben.shared(), "dev", "anna/review", text, None, None).unwrap().unwrap().id
    }

    fn state(&self, id: &str) -> Option<Progressed> {
        self.ben.shared().store.outgoing(id).unwrap().unwrap().progress()
    }

    async fn becomes(&self, id: &str, state: Progressed) {
        assert!(eventually(10, || self.state(id) == Some(state)).await, "{state:?}, not {:?}", self.state(id));
    }

    /// The states Anna's Klopf sent to Ben's.
    fn frames(&self) -> usize {
        progress::heard(self.ben.shared(), &self.anna.id().to_string())
    }

    fn ended(&self) -> Vec<Run> {
        let runs = self.anna.shared().store.runs("review", 100).unwrap();
        runs.into_iter().filter(|r| r.result.is_some()).collect()
    }

    /// Waits for `n` ended runs and a moment more, and says that Ben heard nothing.
    async fn silent_after(&self, n: usize, why: &str) {
        assert!(eventually(10, || self.ended().len() == n).await, "{why}: {n} runs");
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert_eq!(self.frames(), 0, "{why}");
        self.read_all();
    }

    /// As if `review` had fetched what waits: no later run handles it again.
    fn read_all(&self) {
        let store = &self.anna.shared().store;
        if let Some(pos) = store.inbox("review", 0, 100).unwrap().iter().filter_map(|m| m.inbox_pos).max() {
            store.advance_inbox_cursor("review", pos).unwrap();
        }
    }

    /// A connection from Anna's own endpoint, for frames her Klopf would not send.
    async fn as_anna(&self) -> Connection {
        let conn = self.anna.shared().endpoint.connect(self.ben.id(), ALPN).await.unwrap();
        raw_exchange(&conn, &framed(&encode(&Msg::Hello(Hello::request())))).await.unwrap();
        conn
    }
}

async fn tell(conn: &Connection, id: &str, state: &str, seconds: Option<u64>) -> Msg {
    let p = Progress { id: id.into(), state: state.into(), seconds };
    raw_exchange(conn, &framed(&encode(&Msg::Progress(p)))).await.expect("an answer")
}

fn answer(d: &TestDaemon, id: &str) {
    messages::send(d.shared(), "review", "ben/dev", "Yes", Some(id), None).unwrap().unwrap();
}

/// Working, then the answer, and nothing is left. The API says it beside `done`.
#[tokio::test]
async fn working_until_the_answer() {
    let w = world().await;
    w.command("sleep 2", 60).await;
    let id = w.ask("open invoices?");
    w.becomes(&id, Progressed::Working).await;
    let (_, m) = api(&w.ben, Method::GET, &format!("/messages/{id}"), None).await;
    assert_eq!((&m["state"], &m["progress"]), (&json!("done"), &json!("working")));

    answer(&w.anna, &id);
    assert!(eventually(10, || w.state(&id).is_none()).await, "the answer ends it");
    assert!(eventually(10, || w.ended().len() == 1).await);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!((w.state(&id), w.frames()), (None, 1), "nothing more after an answer");
    let (_, m) = api(&w.ben, Method::GET, &format!("/messages/{id}"), None).await;
    assert_eq!(m.get("progress"), None);
}

/// A run without an answer: finished with exit code 0, else stopped. Never why.
#[tokio::test]
async fn a_run_without_an_answer() {
    let w = world().await;
    let path = w.work.path().to_owned();
    w.command("true", 60).await;
    w.becomes(&w.ask("quiet"), Progressed::Finished).await;
    w.command("sleep 1; echo SECRET >&2; exit 1", 60).await;
    let id = w.ask("fails");
    w.becomes(&id, Progressed::Working).await;
    w.becomes(&id, Progressed::Stopped).await;
    w.command("sleep 30", 1).await;
    w.becomes(&w.ask("too long"), Progressed::Stopped).await;
    w.program(&["/no/such/program"], &path, 60).await;
    w.becomes(&w.ask("not there"), Progressed::Stopped).await;
}

/// Klopf stops in the middle: the state ends by itself, by the sender's own clock.
#[tokio::test]
async fn working_ends_by_itself() {
    let w = world().await;
    w.command("sleep 30", 60).await;
    let id = w.ask("hello");
    w.becomes(&id, Progressed::Working).await;
    let World { ben, anna, work: _work } = w;
    anna.shutdown().await;
    let store: &Store = &ben.shared().store;
    let m = store.outgoing(&id).unwrap().unwrap();
    let until = chrono::DateTime::parse_from_rfc3339(m.progress_until.as_deref().unwrap()).unwrap();
    let holds = (until.with_timezone(&chrono::Utc) - chrono::Utc::now()).num_seconds();
    assert!((60..=121).contains(&holds), "what is left of 60 seconds, and a minute: {holds}");
    assert_eq!(m.progress(), Some(Progressed::Working));

    // A page that is open looks again when it ends, though nothing else changes.
    let soon = klopf::daemon::linking::after(Duration::from_secs(2));
    store.set_progress(&m.contact, &id, Progressed::Working, Some(&soon)).unwrap();
    assert_eq!(store.next_progress_end(&now()).unwrap(), Some(soon));
    let past = klopf::daemon::linking::before(Duration::from_secs(1));
    store.set_progress(&m.contact, &id, Progressed::Working, Some(&past)).unwrap();
    assert_eq!(store.outgoing(&id).unwrap().unwrap().progress(), None);
}

/// An open page hears of the end of `working` by itself.
#[tokio::test]
async fn an_open_page_looks_again_when_working_ends() {
    let w = world().await;
    let id = w.ask("hello");
    assert!(eventually(10, || w.ben.shared().store.outgoing(&id).unwrap().unwrap().state == "done").await);
    let conn = w.as_anna().await;
    tell(&conn, &id, "working", Some(3)).await;
    assert_eq!(w.state(&id), Some(Progressed::Working));
    let rev = w.ben.shared().rev();
    assert!(eventually(10, || w.state(&id).is_none()).await);
    assert!(eventually(5, || w.ben.shared().rev() > rev).await, "the page is not told");
}

/// The sentence stands in place of "Delivered": in Activity, on the message's page and under
/// the person's own note. An answer brings "Delivered" back.
#[tokio::test]
async fn the_pages_say_it() {
    let w = world().await;
    let (ben, anna) = (w.ben.shared(), w.anna.id().to_string());
    let asked = w.ask("open invoices?");
    // A person writes to a contact they checked.
    ben.store.set_verified(&anna, &now()).unwrap();
    agents::fetch(ben, w.anna.id()).await.unwrap();
    let token = ben.token().to_owned();
    let fields = [("token", token.as_str()), ("text", "Are you there?"), ("to", "review")];
    assert_eq!(post_form(&w.ben, &format!("/contacts/{anna}/note"), &fields).await.0, StatusCode::OK);
    let mine = || w.anna.shared().store.inbox("review", 0, 9).unwrap().into_iter().find(|m| m.text == "Are you there?");
    assert!(eventually(10, || mine().is_some()).await);
    let note = mine().unwrap().id;
    let seq = ben.store.outgoing(&asked).unwrap().unwrap().seq;
    assert!(eventually(10, || ben.store.outgoing(&note).unwrap().unwrap().state == "done").await);

    let conn = w.as_anna().await;
    for (state, says, class) in [
        ("working", "review is working on it.", "waiting"),
        ("finished", "review has finished. No answer has come.", "waiting"),
        ("stopped", "review stopped before it was done.", "bad"),
    ] {
        tell(&conn, &asked, state, Some(60)).await;
        tell(&conn, &note, state, Some(60)).await;
        let label = format!(r#"<span class="state {class}">{says}</span>"#);
        for path in ["/activity".to_owned(), format!("/activity/{seq}")] {
            let (_, html) = page(&w.ben, &path).await;
            assert!(html.contains(&label), "{path}: {html}");
        }
        let (_, html) = page(&w.ben, &format!("/contacts/{anna}")).await;
        assert!(html.contains(&format!(r#"<p class="note-state">{says}</p>"#)), "{html}");
    }

    answer(&w.anna, &asked);
    assert!(eventually(10, || w.state(&asked).is_none()).await);
    let (_, html) = page(&w.ben, &format!("/activity/{seq}")).await;
    assert!(html.contains(r#"<span class="state done">Delivered</span>"#), "{html}");
}

/// The switch on the agent's page: on for a first command, and as it was left after that.
#[tokio::test]
async fn the_switch_on_the_agents_page() {
    let w = world().await;
    let token = api_token(&w.anna);
    let form = async || {
        let (_, html) = page(&w.anna, "/agents").await;
        html.split(r#"id="on-message-review""#).nth(1).unwrap().split("</form>").next().unwrap().to_owned()
    };
    let on = r#"name="tell-progress" value="1" checked"#;
    let tells = || w.anna.shared().store.agent("review").unwrap().unwrap().on_message.tell_progress;
    let html = form().await;
    assert!(
        html.contains(on) && html.contains(text::TELL_PROGRESS) && html.contains(text::TELL_PROGRESS_HINT),
        "{html}"
    );
    assert!(!tells(), "the page only says what a first command gets");

    let save = async |tell: bool| {
        let mut fields = vec![("token", token.as_str()), ("level", "command"), ("command", "/usr/bin/true")];
        if tell {
            fields.push(("tell-progress", "1"));
        }
        let (_, html) = post_form(&w.anna, "/agents/review/on-message", &fields).await;
        assert!(html.contains(text::SAVED), "{html}");
        assert_eq!(tells(), tell);
        assert_eq!(form().await.contains(on), tell);
    };
    save(false).await;
    save(true).await;
    save(false).await;

    // The form for a new agent has it too.
    let (_, html) = page(&w.anna, "/agents").await;
    assert!(html.contains("tell-hint-new"), "{html}");
}

/// A script that answers at once says nothing before. One that takes longer says that it works.
#[tokio::test]
async fn a_script_answers_and_needs_no_end() {
    let w = world_with(Timing { tell: Duration::from_secs(1), ..timing() }).await;
    let file = w.anna.dir.path().join("scripts/review");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "#!/bin/sh\nread -r m\n[ \"$m\" = slow ] && sleep 3\n[ \"$m\" = bad ] && exit 1\necho hi\n")
        .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).unwrap();
    w.program(&[file.to_str().unwrap()], w.work.path(), 60).await;
    let answers = || w.ben.shared().store.inbox("dev", 0, 9).unwrap();
    w.ask("quick");
    w.ask("bad");
    assert!(eventually(10, || answers().len() == 2).await);
    w.silent_after(w.ended().len().max(1), "answered at once").await;
    assert_eq!(answers().iter().filter(|m| m.failed && m.text == text::SCRIPT_SORRY).count(), 1);

    let id = w.ask("slow");
    w.becomes(&id, Progressed::Working).await;
    assert!(eventually(10, || answers().len() == 3).await);
    assert_eq!((w.state(&id), w.frames()), (None, 1));
}

/// Who may not hear of it hears nothing: each case with a run, or with none where the message
/// starts none.
#[tokio::test]
async fn cases_without_a_word() {
    let w = world().await;
    let ben = w.ben.id().to_string();
    let store = &w.anna.shared().store;
    w.command("sleep 0.5", 60).await;

    // The agent's switch, which stays as it is with every other change.
    let a = on_message(&w.anna, json!({ "level": "command", "tellProgress": false })).await;
    assert_eq!(a["onMessage"]["tellProgress"], false);
    let a = on_message(&w.anna, json!({ "level": "command", "command": ["/bin/sleep", "0.4"] })).await;
    assert_eq!(a["onMessage"]["tellProgress"], false, "a new command does not turn it on again");
    w.ask("switch off");
    w.silent_after(1, "the agent's switch is off").await;
    on_message(&w.anna, json!({ "level": "command", "tellProgress": true })).await;

    // What goes to Ben waits for Anna. A state must not go past her.
    store.set_hold_outgoing(&ben, true).unwrap();
    w.ask("held out");
    w.silent_after(2, "Ask me before anything is sent").await;
    store.set_hold_outgoing(&ben, false).unwrap();

    // Passed on or discarded: Ben cannot tell the two apart.
    store.set_hold_incoming(&ben, true).unwrap();
    let ids = [w.ask("pass"), w.ask("discard")];
    assert!(eventually(10, || store.held_incoming().unwrap().len() == 2).await);
    for m in store.held_incoming().unwrap() {
        let what = if m.id == ids[0] { "pass" } else { "discard" };
        let (status, e) = api(&w.anna, Method::POST, &format!("/messages/{}/{what}", m.seq), None).await;
        assert_eq!(status, StatusCode::OK, "{e}");
    }
    w.silent_after(3, "Show me messages first").await;
    let same = ids.map(|id| w.ben.shared().store.outgoing(&id).unwrap().unwrap());
    assert_eq!((&same[0].state, same[0].progress()), (&same[1].state, same[1].progress()));
    store.set_hold_incoming(&ben, false).unwrap();

    // An answer of an agent asks nothing.
    let out = messages::send(w.anna.shared(), "review", "ben/dev", "You?", None, None).unwrap().unwrap();
    messages::send(w.ben.shared(), "dev", "anna/review", "Me", Some(&out.id), None).unwrap().unwrap();
    w.silent_after(4, "an agent's answer").await;

    // Not ticked, not verified, paused: nothing starts, and nothing is said.
    on_message(&w.anna, json!({ "level": "command", "triggers": { "contacts": [] } })).await;
    w.ask("not ticked");
    w.silent_after(4, "not ticked").await;
    on_message(&w.anna, json!({ "level": "command", "triggers": { "contacts": [ben] } })).await;
    store.pause_command("review", 1).unwrap();
    w.ask("paused");
    w.silent_after(4, "paused").await;
    assert!(store.resume_command("review").unwrap());
    store.set_locked(&ben, true).unwrap();
    w.ask("locked");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(w.frames(), 0, "locked");
}

/// A message that waited for the person stays a secret when the switch is off again: a later run
/// handles it and says nothing of it.
#[tokio::test]
async fn a_message_passed_on_stays_a_secret() {
    let w = world().await;
    let store = &w.anna.shared().store;
    w.command("true", 60).await;
    store.set_hold_incoming(&w.ben.id().to_string(), true).unwrap();
    let held = w.ask("held");
    assert!(eventually(10, || store.held_incoming().unwrap().len() == 1).await);
    // The times of the store are in seconds.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    messages::pass_held_incoming(w.anna.shared(), store.held_incoming().unwrap()[0].seq).unwrap();
    assert!(eventually(10, || w.ended().len() == 1).await);
    store.set_hold_incoming(&w.ben.id().to_string(), false).unwrap();
    w.becomes(&w.ask("later"), Progressed::Finished).await;
    assert_eq!((w.state(&held), w.frames()), (None, 1));
}

/// A Klopf that does not know the frame gets none.
#[tokio::test]
async fn an_older_klopf_gets_no_frame() {
    let w = world_with(Timing { wait: Duration::from_millis(1500), ..timing() }).await;
    w.command("sleep 0.5", 60).await;
    let id = w.ask("hello");
    assert!(eventually(10, || w.ben.shared().store.outgoing(&id).unwrap().unwrap().state == "done").await);
    // Ben's Klopf, as it was before: the last hello counts.
    let conn = w.ben.shared().endpoint.connect(w.anna.id(), ALPN).await.unwrap();
    let old = Hello { features: vec!["card".into(), "person".into()], ..Hello::request() };
    raw_exchange(&conn, &framed(&encode(&Msg::Hello(old)))).await.unwrap();
    w.silent_after(1, "no feature").await;
}

/// Frames that change nothing, a time that is cut, and the limit per minute, which messages do
/// not share.
#[tokio::test]
async fn what_the_receiving_side_takes() {
    let w = world().await;
    let id = w.ask("hello");
    assert!(eventually(10, || w.ben.shared().store.outgoing(&id).unwrap().unwrap().state == "done").await);
    let conn = w.as_anna().await;
    for (id, state) in [("01NOBODY", "working"), (&id, "dancing")] {
        assert!(matches!(tell(&conn, id, state, None).await, Msg::Result(_)), "the answer does not tell");
    }
    assert_eq!(w.state(&id), None);

    // A year is cut to the longest run and a minute.
    tell(&conn, &id, "working", Some(365 * 86_400)).await;
    let m = w.ben.shared().store.outgoing(&id).unwrap().unwrap();
    assert_eq!(m.progress(), Some(Progressed::Working));
    let until = m.progress_until.unwrap();
    assert!(until <= klopf::daemon::linking::after(progress::LONGEST), "{until}");
    tell(&conn, &id, "stopped", None).await;
    assert_eq!(w.state(&id), Some(Progressed::Stopped));

    // Too late: the answer is there.
    answer(&w.anna, &id);
    assert!(eventually(10, || w.state(&id).is_none()).await);
    tell(&conn, &id, "working", Some(60)).await;
    assert_eq!(w.state(&id), None);

    // Someone else's message: another contact cannot say anything of it.
    let other = w.ask("again");
    assert!(!w.ben.shared().store.set_progress("another-device", &other, Progressed::Working, None).unwrap());

    while w.frames() < messages::RATE_LIMIT {
        assert!(matches!(tell(&conn, "01NOBODY", "working", None).await, Msg::Result(_)));
    }
    match tell(&conn, "01NOBODY", "working", None).await {
        Msg::Error(e) => assert!(e.code == ErrorCode::Busy && e.retry_after.is_some(), "{e:?}"),
        other => panic!("{other:?}"),
    }
    messages::send(w.anna.shared(), "review", "ben/dev", "Still open", None, None).unwrap().unwrap();
    let texts = || w.ben.shared().store.inbox("dev", 0, 9).unwrap().iter().any(|m| m.text == "Still open");
    assert!(eventually(10, texts).await, "a message gets through");
}

/// Two contacts wait for one run: each hears of its own message, and of the newest 20.
#[tokio::test]
async fn each_contact_hears_of_its_own() {
    let lookup = Default::default();
    let (ben, carl) = (start(&lookup).await, start(&lookup).await);
    let anna = start_timed(&lookup, Timing { wait: Duration::from_secs(3), ..timing() }).await;
    for (d, name) in [(&ben, "Ben"), (&carl, "Carl"), (&anna, "Anna")] {
        set_up(d, name, "Laptop");
    }
    agents::add(anna.shared(), "review", "").unwrap().unwrap();
    agents::set_visibility(anna.shared(), "review", &[ALL.into()]).unwrap();
    for d in [&ben, &carl] {
        link_by_invite(d, &anna).await;
        agents::add(d.shared(), "dev", "").unwrap().unwrap();
        anna.shared().store.set_verified(&d.id().to_string(), &now()).unwrap();
    }
    let work = tempfile::tempdir().unwrap();
    let body = json!({
        "level": "command", "command": ["/bin/sh", "-c", "true"], "cwd": work.path().to_str().unwrap(),
        "triggers": { "contacts": [ben.id().to_string(), carl.id().to_string()] },
    });
    on_message(&anna, body).await;
    let ask = |d: &TestDaemon, n: usize| -> Vec<String> {
        let send = |i| messages::send(d.shared(), "dev", "anna/review", &format!("{i}"), None, None);
        (0..n).map(|i| send(i).unwrap().unwrap().id).collect()
    };
    let (bens, carls) = (ask(&ben, 22), ask(&carl, 1));
    let state = |d: &TestDaemon, id: &str| d.shared().store.outgoing(id).unwrap().unwrap().progress();
    let told = || bens.iter().filter(|id| state(&ben, id) == Some(Progressed::Finished)).count();
    assert!(
        eventually(15, || told() == 20 && state(&carl, &carls[0]) == Some(Progressed::Finished)).await,
        "{}",
        told()
    );
    assert_eq!((state(&ben, &bens[0]), state(&ben, &bens[1])), (None, None), "the oldest two are left out");
    let heard = |d: &TestDaemon| progress::heard(d.shared(), &anna.id().to_string());
    assert_eq!((heard(&ben), heard(&carl)), (20, 1));
}
