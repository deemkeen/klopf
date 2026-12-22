//! SPEC-WRITE, "An agent's script": Anna says what her agent `books` should do with a
//! message, her AI program writes a script, she reads it and uses it, and from then on it
//! answers Ben. The AI programs are stand-ins: no test starts a real one.

mod common;

use std::{path::PathBuf, time::Duration};

use common::*;
use klopf::{
    daemon::{agents, messages, scripts, writing},
    http::text,
    proto::msg::now,
    store::{ALL, Agent, Level, Message},
};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

const WORDS: &str = "Answer disk with how full the disk is.";

/// Ben and Anna, linked and verified. Anna's agent `books` is visible to Ben, his
/// agent `dev` to her. Anna's Klopf looks for AI programs in `bin` only.
struct World {
    ben: TestDaemon,
    anna: TestDaemon,
    bin: tempfile::TempDir,
}

async fn world() -> World {
    let (ben, anna, _lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    agents::add(ben.shared(), "dev", "").unwrap().unwrap();
    agents::set_visibility(ben.shared(), "dev", &[ALL.into()]).unwrap();
    agents::add(anna.shared(), "books", "").unwrap().unwrap();
    agents::set_visibility(anna.shared(), "books", &[ALL.into()]).unwrap();
    anna.shared().store.set_verified(&ben.id().to_string(), &now()).unwrap();
    ben.shared().store.set_verified(&anna.id().to_string(), &now()).unwrap();
    let bin = tempfile::tempdir().unwrap();
    anna.shared().writers.look_in(bin.path(), Duration::from_secs(10));
    World { ben, anna, bin }
}

fn script(program: &str) -> Value {
    json!({ "script": {
        "kind": "read", "label": "Says how full the disk is", "program": program,
        "note": "Assumes df is there.",
    } })
}

/// Answers each message with its text in front of it, and notes every start in `starts`.
fn echo(starts: &std::path::Path) -> String {
    format!("#!/bin/sh\necho start >> '{}'\nprintf 'You said: '\ncat\n", starts.display())
}

impl World {
    /// A stand-in for Claude Code that keeps what it got and prints `answer`.
    fn claude(&self, answer: &Value) {
        use std::os::unix::fs::PermissionsExt;
        let file = |name: &str| self.bin.path().join(name);
        std::fs::write(file("answer.json"), answer.to_string()).unwrap();
        let body = format!(
            "#!/bin/sh\ncat > '{}'\nprintf '%s\\n' \"$@\" > '{}'\ncat '{}'\n",
            file("stdin").display(),
            file("args").display(),
            file("answer.json").display()
        );
        std::fs::write(file(".tmp"), body).unwrap();
        std::fs::set_permissions(file(".tmp"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(file(".tmp"), file("claude")).unwrap();
    }

    fn got(&self, what: &str) -> String {
        std::fs::read_to_string(self.bin.path().join(what)).unwrap_or_default()
    }

    async fn page(&self) -> String {
        let (status, html) = page(&self.anna, "/agents/books/script").await;
        assert_eq!(status, StatusCode::OK);
        html
    }

    async fn form(&self, action: &str, fields: &[(&str, &str)]) -> String {
        let token = self.anna.shared().token().to_owned();
        let mut all = vec![("token", token.as_str())];
        all.extend_from_slice(fields);
        let (status, html) = post_form(&self.anna, &format!("/agents/books/script/{action}"), &all).await;
        assert_eq!(status, StatusCode::OK, "{action}: {html}");
        html
    }

    /// "Write it with Claude Code", and the page once the run ended.
    async fn write(&self, words: &str) -> String {
        let html = self.form("write", &[("program", "claude"), ("words", words)]).await;
        assert!(html.contains("is writing…"), "{html}");
        self.ended().await
    }

    async fn ended(&self) -> String {
        assert!(eventually(20, || writing::idle(self.anna.shared())).await, "the run did not end");
        self.page().await
    }

    fn agent(&self) -> Agent {
        self.anna.shared().store.agent("books").unwrap().unwrap()
    }

    fn draft(&self) -> Option<scripts::Script> {
        scripts::draft(self.anna.shared(), &self.agent()).unwrap()
    }

    fn used(&self) -> Option<scripts::Script> {
        scripts::used(self.anna.shared(), &self.agent()).unwrap()
    }

    fn file(&self) -> PathBuf {
        scripts::path(self.anna.shared(), "books")
    }

    /// "Use this script" for the draft, with Ben ticked or nobody.
    async fn use_it(&self, ben: bool) -> String {
        let sha = self.draft().expect("a draft").sha256();
        let tick = format!("trigger-{}", self.ben.id());
        let mut fields = vec![("sha256", sha.as_str())];
        if ben {
            fields.push((&tick, "1"));
        }
        self.form("use", &fields).await
    }

    /// Writes the script by hand, uses it and lets Ben start it.
    async fn with_script(&self, program: &str) {
        self.form("save", &[("label", "Answers"), ("kind", "read"), ("text", program)]).await;
        let html = self.use_it(true).await;
        assert!(html.contains(&text::script_in_use("books")), "{html}");
    }

    fn send(&self, from: &str, text: &str, reply_to: Option<&str>) -> String {
        let to = format!("{}/books", self.anna.id());
        messages::send(self.ben.shared(), from, &to, text, reply_to, None).unwrap().unwrap().id
    }

    /// What `books` wrote to Ben's mailbox `to`, oldest first.
    fn answers(&self, to: &str) -> Vec<Message> {
        self.ben.shared().store.inbox(to, 0, 100).unwrap()
    }

    /// The notes `books` wrote to Ben as a person.
    fn notes(&self) -> Vec<String> {
        let all = self.ben.shared().store.person_notes(&self.anna.id().to_string(), "").unwrap();
        all.into_iter().filter(|m| m.direction.is_in()).map(|m| m.text).collect()
    }

    /// Waits until no run of `books` waits or runs and its inbox is read.
    async fn quiet(&self) {
        let shared = self.anna.shared();
        assert!(eventually(20, || !shared.runner.busy("books")).await, "the run did not end");
    }

    fn unread(&self) -> usize {
        let store = &self.anna.shared().store;
        store.inbox("books", store.inbox_cursor("books").unwrap(), 100).unwrap().len()
    }
}

fn card<'a>(html: &'a str, id: &str) -> &'a str {
    let start = html.find(&format!(r#"id="{id}""#)).unwrap_or_else(|| panic!("no card {id}: {html}"));
    let end = html[start..].find("</section>").expect("the card's end");
    &html[start..start + end]
}

/// The whole way: words, a script to read, "Use this script", and Ben gets an answer.
#[tokio::test]
async fn from_words_to_an_answer() {
    let w = world().await;
    let starts = w.bin.path().join("starts");
    w.claude(&script(&echo(&starts)));

    let html = w.page().await;
    assert!(card(&html, "write").contains("What should books do with a message?"), "{html}");
    assert!(!html.contains(r#"id="draft""#) && !html.contains(r#"id="used""#), "{html}");

    // It is written and waits. Nothing of it runs, also not when Ben writes.
    let html = w.write(WORDS).await;
    let draft = card(&html, "draft");
    assert!(draft.contains(text::SCRIPT_DRAFT_TITLE) && draft.contains("Claude Code wrote a script."), "{draft}");
    assert!(draft.contains("Says how full the disk is") && draft.contains("Written by Claude Code"), "{draft}");
    assert!(draft.contains("It only looks.") && draft.contains("It assumed: Assumes df is there."), "{draft}");
    assert!(draft.contains("printf &#39;You said: &#39;"), "the person reads the program: {draft}");
    assert!(w.got("args").contains("You write a script for Klopf."), "{}", w.got("args"));
    assert!(w.got("stdin").contains(WORDS), "{}", w.got("stdin"));
    assert_eq!(w.agent().on_message.level, Level::Nothing);
    assert!(!w.file().exists());
    w.send("dev", "too early", None);
    assert!(eventually(10, || w.unread() == 1).await);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(!starts.exists(), "a draft never runs");

    // "Use this script", started by Ben.
    let html = w.use_it(true).await;
    assert!(card(&html, "used").contains("Ben may start it."), "{html}");
    assert!(!html.contains(r#"id="draft""#), "{html}");
    let a = w.agent();
    assert_eq!(a.on_message.command, [w.file().to_str().unwrap()]);
    assert_eq!((a.on_message.level, a.on_message.triggers.contacts), (Level::Command, vec![w.ben.id().to_string()]));
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(w.file().metadata().unwrap().permissions().mode() & 0o777, 0o700);

    // The next message starts it. What waited before is answered too.
    w.send("dev", "now", None);
    assert!(eventually(20, || w.answers("dev").len() == 2).await);
    let texts: Vec<String> = w.answers("dev").into_iter().map(|m| m.text).collect();
    assert_eq!(texts, ["You said: too early", "You said: now"]);
}

/// Klopf starts the script once for each message and answers an agent and the person.
#[tokio::test]
async fn each_message_gets_its_own_answer() {
    let w = world().await;
    let starts = w.bin.path().join("starts");
    w.with_script(&echo(&starts)).await;
    let first = w.send("dev", "one; $(touch /tmp/never) `id`", None);
    w.send("dev", "two\nlines", None);
    let anna = w.ben.shared().store.contact(&w.anna.id().to_string()).unwrap().unwrap();
    messages::send_as_person_to_agent(w.ben.shared(), &anna, "books", "from Ben", None, None).unwrap().unwrap();

    assert!(eventually(20, || w.answers("dev").len() == 2 && w.notes().len() == 1).await);
    let texts: Vec<String> = w.answers("dev").into_iter().map(|m| m.text).collect();
    assert_eq!(texts, ["You said: one; $(touch /tmp/never) `id`", "You said: two\nlines"], "the text as it is");
    assert_eq!(w.answers("dev")[0].reply_to.as_deref(), Some(first.as_str()));
    assert_eq!(w.notes(), ["You said: from Ben"]);
    w.quiet().await;
    assert_eq!(std::fs::read_to_string(&starts).unwrap().lines().count(), 3, "no message runs it twice");
    assert_eq!(w.unread(), 0);
    let run = w.anna.shared().store.runs("books", 1).unwrap().remove(0);
    assert_eq!(run.result.as_deref(), Some("ok"));
    // The log says what happened to each, without any text of a message.
    let log = klopf::daemon::runner::log_tail(w.anna.shared(), "books", 50).unwrap_or_default();
    assert!(!log.contains("You said") && !log.contains("touch"), "{log}");
}

/// A script that fails, prints nothing or is not there: Ben hears that it did not work, and
/// not why.
#[tokio::test]
async fn a_failure_tells_the_sender_nothing_but_that() {
    let w = world().await;
    w.with_script(
        "#!/bin/sh\ncase $(cat) in\n  fail) echo half; echo 'SECRET-REASON' >&2; exit 3 ;;\n  empty) ;;\n  *) echo fine ;;\nesac\n",
    )
    .await;
    for m in ["fail", "empty", "ok"] {
        w.send("dev", m, None);
    }
    assert!(eventually(20, || w.answers("dev").len() == 3).await);
    let texts: Vec<String> = w.answers("dev").into_iter().map(|m| m.text).collect();
    assert_eq!(texts, [text::SCRIPT_SORRY, text::SCRIPT_SORRY, "fine"]);
    let marks: Vec<bool> = w.answers("dev").into_iter().map(|m| m.failed).collect();
    assert_eq!(marks, [true, true, false], "Klopf marks its own answer for a script");
    w.quiet().await;
    let log = klopf::daemon::runner::log_tail(w.anna.shared(), "books", 50).unwrap_or_default();
    assert!(log.contains("SECRET-REASON"), "the person reads why: {log}");
    let html = w.page().await;
    assert!(card(&html, "used").contains("SECRET-REASON"), "{html}");
}

/// One time limit for the whole run: the script is ended, the sender hears it.
#[tokio::test]
async fn the_time_limit_ends_a_script() {
    let w = world().await;
    w.with_script("#!/bin/sh\nsleep 30\necho late\n").await;
    let update = json!({ "level": "command", "runMinutes": 1 });
    let (status, body) = api(&w.anna, Method::PUT, "/agents/books/on-message", Some(update)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    w.send("dev", "hello", None);
    assert!(eventually(20, || w.answers("dev").len() == 1).await);
    assert_eq!(w.answers("dev")[0].text, text::SCRIPT_SORRY);
    w.quiet().await;
    let run = w.anna.shared().store.runs("books", 1).unwrap().remove(0);
    assert_eq!(run.result.as_deref(), Some("timeout"));
}

/// Who may not start it gets nothing from it, also when another message starts a run; and
/// an agent's answer is never answered.
#[tokio::test]
async fn it_answers_only_who_may_start_it() {
    let w = world().await;
    let starts = w.bin.path().join("starts");
    w.with_script(&echo(&starts)).await;
    // Nobody ticked: the message waits, nothing runs.
    let html = w.form("who", &[]).await;
    assert!(card(&html, "used").contains("Nobody may start it yet."), "{html}");
    w.send("dev", "am I allowed?", None);
    assert!(eventually(10, || w.unread() == 1).await);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(!starts.exists());
    // A run that something else starts passes it over.
    klopf::daemon::runner::wake(w.anna.shared(), "books", "", klopf::store::RunReason::Startup);
    assert!(eventually(10, || w.unread() == 0).await);
    w.quiet().await;
    assert!(!starts.exists() && w.answers("dev").is_empty(), "not chosen under who may start it");

    // Ben is ticked again: his agent's answer to a message of `books` gets none back.
    let tick = format!("trigger-{}", w.ben.id());
    w.form("who", &[(&tick, "1")]).await;
    let asked = messages::send(w.anna.shared(), "books", &format!("{}/dev", w.ben.id()), "question?", None, None)
        .unwrap()
        .unwrap();
    assert!(eventually(10, || w.answers("dev").len() == 1).await);
    w.send("dev", "the answer", Some(&asked.id));
    assert!(eventually(10, || w.unread() == 0 && w.anna.shared().store.inbox("books", 0, 9).unwrap().len() == 2).await);
    w.quiet().await;
    assert!(!starts.exists(), "two programs would write to each other without end");
    assert_eq!(w.answers("dev").len(), 1);
}

/// The person uses what they read: another text under the button is refused, and a new text
/// under the same path is a change of the command that Klopf records and tells.
#[tokio::test]
async fn only_the_text_one_read_is_used() {
    let w = world().await;
    w.form("save", &[("label", "One"), ("kind", "read"), ("text", "#!/bin/sh\necho one\n")]).await;
    let read = w.draft().unwrap().sha256();
    w.form("save", &[("label", "Two"), ("kind", "change"), ("text", "#!/bin/sh\necho two\n")]).await;
    let html = w.form("use", &[("sha256", &read)]).await;
    assert!(card(&html, "draft").contains(text::SCRIPT_NOT_WHAT_YOU_READ), "{html}");
    assert!(!w.file().exists() && w.agent().on_message.level == Level::Nothing);

    let changes = || w.anna.shared().store.command_events(Some("books"), 100).unwrap().len();
    w.use_it(true).await;
    assert_eq!(changes(), 1);

    w.form("save", &[("label", "Three"), ("kind", "read"), ("text", "#!/bin/sh\necho three\n")]).await;
    assert_eq!(std::fs::read_to_string(w.file()).unwrap(), "#!/bin/sh\necho two\n", "in use until replaced");
    let html = w.page().await;
    assert!(html.contains(text::SCRIPT_USE_INSTEAD) && card(&html, "used").contains("Two"), "{html}");
    w.use_it(true).await;
    assert_eq!(changes(), 2, "the same path, another text");
    assert_eq!(w.used().unwrap().label, "Three");

    // A script without an interpreter is not even a draft, and nothing typed is lost.
    let html = w.form("save", &[("label", "Four"), ("kind", "read"), ("text", "echo four")]).await;
    assert!(html.contains(text::SCRIPT_NEEDS_INTERPRETER) && html.contains("echo four"), "{html}");
    assert_eq!(w.draft(), None);
}

/// "What should be different?": the program gets the script and the words, and the script in
/// use stays until the person uses the new one.
#[tokio::test]
async fn the_ai_changes_a_script_in_use() {
    let w = world().await;
    w.claude(&script("#!/bin/sh\necho old\n"));
    w.write(WORDS).await;
    w.use_it(true).await;
    w.claude(&script("#!/bin/sh\necho new\n"));
    w.form("improve", &[("tool", "used"), ("program", "claude"), ("words", "In German, please.")]).await;
    let html = w.ended().await;
    assert!(w.got("stdin").contains("echo old") && w.got("stdin").contains("In German, please."));
    assert!(card(&html, "draft").contains("Claude Code changed it."), "{html}");
    assert_eq!(std::fs::read_to_string(w.file()).unwrap(), "#!/bin/sh\necho old\n");
    let draft = w.draft().unwrap();
    assert_eq!(draft.program, "#!/bin/sh\necho new\n");
    assert_eq!(draft.by.unwrap().words, text::words_then(WORDS, "In German, please."));

    // Nothing is kept of an answer that does not fit, or of a refusal; the words stay.
    w.claude(&script("echo no interpreter\n"));
    w.form("improve", &[("tool", "draft"), ("program", "claude"), ("words", "Shorter.")]).await;
    let html = w.ended().await;
    assert!(html.contains("What Claude Code wrote did not fit") && html.contains("Shorter."), "{html}");
    w.claude(&json!({ "script": null, "note": "A script cannot phone." }));
    let html = w.write("Phone me.").await;
    assert!(html.contains("Claude Code wrote nothing: A script cannot phone.") && html.contains("Phone me."), "{html}");
    assert_eq!(w.draft().unwrap().program, "#!/bin/sh\necho new\n");

    // Activity says who wrote for which agent, without the words.
    let (_, html) = page(&w.anna, "/activity?show=all").await;
    assert!(html.contains("Claude Code wrote a script for books."), "{html}");
    assert!(!html.contains("Phone me."), "{html}");
}

/// "Stop using it" keeps the script as the draft; "Throw it away" asks first; and the
/// agent's scripts go with the agent.
#[tokio::test]
async fn it_stops_and_goes() {
    let w = world().await;
    let starts = w.bin.path().join("starts");
    w.with_script(&echo(&starts)).await;
    let html = w.form("unuse", &[]).await;
    assert!(card(&html, "draft").contains(text::SCRIPT_STOPPED), "{html}");
    assert_eq!(w.agent().on_message.level, Level::Nothing);
    w.send("dev", "still there?", None);
    assert!(eventually(10, || w.unread() == 1).await);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(!starts.exists());

    let html = w.form("discard", &[]).await;
    assert!(html.contains(text::SCRIPT_THROW_AWAY_ASK) && w.draft().is_some(), "{html}");
    let html = w.form("discard", &[("step", "do")]).await;
    assert!(html.contains(text::SCRIPT_THROWN_AWAY) && !html.contains(r#"id="draft""#), "{html}");
    assert!(w.draft().is_none() && !w.file().exists());

    w.with_script(&echo(&starts)).await;
    assert!(agents::delete(w.anna.shared(), "books").unwrap());
    assert!(!w.file().exists());
    agents::add(w.anna.shared(), "books", "").unwrap().unwrap();
    assert!(w.draft().is_none() && w.used().is_none(), "a new agent with the name starts without it");
}

/// The page shows what hinders an answer and solves it there: Ben does not see the agent.
/// The Agents page leads to it. Klopf's own agents have no script, and a form without the
/// page's token does nothing.
#[tokio::test]
async fn the_page_leads_to_an_answer() {
    let w = world().await;
    let (_, html) = page(&w.anna, "/agents").await;
    assert!(html.contains(r#"href="/agents/books/script">Let your AI write what it does"#), "{html}");
    agents::set_visibility(w.anna.shared(), "books", &[]).unwrap();
    w.with_script("#!/bin/sh\necho hi\n").await;
    let html = w.page().await;
    assert!(card(&html, "used").contains("Ben does not see books yet"), "{html}");
    let ben = w.ben.id().to_string();
    let html = w.form("show", &[("contact", &ben)]).await;
    assert!(card(&html, "used").contains("Ben sees books now.") && !html.contains("does not see"), "{html}");
    assert!(w.agent().visible_to_contact(&ben));
    let (_, html) = page(&w.anna, "/agents").await;
    assert!(html.contains("It answers with a script: Answers"), "{html}");

    let (_, html) = post_form(&w.anna, "/agents/books/script/unuse", &[("token", "wrong")]).await;
    assert!(!html.contains(text::SCRIPT_STOPPED) && w.used().is_some(), "{html}");
    for other in ["tasks", "diagnose", "nobody"] {
        let (status, html) = page(&w.anna, &format!("/agents/{other}/script")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(!html.contains(r#"id="write""#), "{other}: {html}");
    }
}
