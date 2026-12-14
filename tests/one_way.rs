//! What the test of the portal by hand found (UX test of 0.6.0): one way to a thing on the
//! other computer. The box "at any time" with the approval, a task that comes by itself for
//! what changes, a thing of the draft changed by the AI program, giving back without a
//! question to the other person, and cleaning up with the end of a task.

mod common;

use std::time::Duration;

use common::*;
use klopf::{
    daemon::{work, writing},
    http::text,
    proto::msg::now,
};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

struct World {
    ben: TestDaemon,
    anna: TestDaemon,
    bin: tempfile::TempDir,
}

async fn world() -> World {
    let (ben, anna, _lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Server");
    link_by_invite(&ben, &anna).await;
    let (ben_id, anna_id) = (ben.id().to_string(), anna.id().to_string());
    anna.shared().store.set_verified(&ben_id, &now()).unwrap();
    ben.shared().store.set_verified(&anna_id, &now()).unwrap();
    let (status, body) =
        api(&anna, Method::PATCH, &format!("/contacts/{ben_id}"), Some(json!({ "mayPropose": true }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let bin = tempfile::tempdir().unwrap();
    ben.shared().writers.look_in(bin.path(), Duration::from_secs(10));
    let w = World { ben, anna, bin };
    w.says(&w.ben, &w.work(), r#"id="write""#).await;
    w
}

fn thing(name: &str, kind: &str, label: &str, program: &str) -> Value {
    json!({ "things": [{ "name": name, "kind": kind, "label": label, "run": ["/bin/sh", "{program}"],
                         "params": {}, "program": program, "note": "Nothing assumed." }] })
}

impl World {
    fn work(&self) -> String {
        format!("/contacts/{}/work", self.anna.id())
    }

    fn talk(&self) -> String {
        format!("/contacts/{}", self.ben.id())
    }

    /// A stand-in for Claude Code that answers `answer` and keeps what it was asked.
    fn claude(&self, answer: &Value) {
        use std::os::unix::fs::PermissionsExt;
        let dir = self.bin.path();
        std::fs::write(dir.join("answer"), answer.to_string()).unwrap();
        let script = format!("#!/bin/sh\ncat > '{0}/asked'\ncat '{0}/answer'\n", dir.display());
        let tmp = dir.join(".claude.tmp");
        std::fs::write(&tmp, script).unwrap();
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(&tmp, dir.join("claude")).unwrap();
    }

    fn asked(&self) -> String {
        std::fs::read_to_string(self.bin.path().join("asked")).unwrap()
    }

    async fn says(&self, d: &TestDaemon, path: &str, what: &str) -> String {
        for _ in 0..75 {
            let (_, html) = page(d, path).await;
            if html.contains(what) {
                return html;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        panic!("{path} never said {what}: {}", page(d, path).await.1);
    }

    async fn ben_does(&self, action: &str, fields: &[(&str, &str)]) -> String {
        post(&self.ben, &format!("{}/{action}", self.work()), fields).await
    }

    /// "Write it with Claude Code", and the page once it wrote.
    async fn write(&self, words: &str) -> String {
        self.ben_does("new/write", &[("program", "claude"), ("words", words)]).await;
        self.wrote().await
    }

    async fn wrote(&self) -> String {
        assert!(eventually(20, || writing::idle(self.ben.shared())).await, "the run did not end");
        page(&self.ben, &self.work()).await.1
    }

    fn draft(&self) -> work::Draft {
        work::draft(self.ben.shared(), &self.anna.id().to_string()).unwrap()
    }

    async fn approvals(&self) -> Vec<Value> {
        api(&self.anna, Method::GET, "/approvals", None).await.1.as_array().unwrap().clone()
    }

    fn toolbox(&self) -> Vec<String> {
        let rows = self.anna.shared().store.toolbox(&self.ben.id().to_string()).unwrap();
        rows.into_iter().map(|t| t.tool.name).collect()
    }

    fn at_any_time(&self) -> Vec<String> {
        self.anna.shared().store.diagnosis(&self.ben.id().to_string()).unwrap()
    }

    fn program(&self, name: &str) -> std::path::PathBuf {
        self.ben.shared().data_dir.join("written").join(self.anna.id().to_string()).join(name)
    }
}

/// The cards of the page, from the top.
fn order(html: &str) -> Vec<&'static str> {
    let mut at: Vec<(usize, &str)> =
        ["draft", "write", "may"].iter().filter_map(|id| Some((html.find(&format!(r#" id="{id}""#))?, *id))).collect();
    at.sort();
    at.into_iter().map(|(_, id)| id).collect()
}

async fn post(d: &TestDaemon, path: &str, fields: &[(&str, &str)]) -> String {
    let token = d.shared().token().to_owned();
    let mut all = vec![("token", token.as_str())];
    all.extend_from_slice(fields);
    let (status, html) = post_form(d, path, &all).await;
    assert_eq!(status, StatusCode::OK, "{path}: {html}");
    html
}

/// A look: described, sent, approved with one click, done. The box stands ticked on Anna's
/// card; Ben's page asks by itself and offers "Do it". Giving it back asks no one.
#[tokio::test]
async fn a_look_works_after_one_approval_and_is_given_back_without_one() {
    let w = world().await;
    w.claude(&thing("say_hello", "read", "Say hello", "#!/bin/sh\necho hello from anna\n"));
    let html = w.write("Say hello.").await;
    assert!(html.contains("Claude Code wrote 1 thing."), "{html}");
    assert!(w.draft().task.is_none(), "a look needs no task");
    let html = w.ben_does("new/send", &[]).await;
    assert!(html.contains("Sent to Anna."), "{html}");
    assert!(html.contains("Waits at Anna") && html.contains("<li>Say hello</li>"), "Ben sees what waits: {html}");

    // Anna's side: Klopf's own row does not say that nothing waits.
    let html = w.says(&w.anna, &w.talk(), "Ben would like these tools:").await;
    assert!(html.contains("Ben may look at this at any time"), "{html}");
    assert!(html.contains(r#"name="looks" value="1" form="approve-"#) && html.contains(" checked>"), "{html}");
    assert!(html.contains(r#"class="waiting" data-start="here""#), "it opens at the decision: {html}");
    let (_, home) = page(&w.anna, "/").await;
    assert!(home.contains("1 decision waits in a conversation.") && !home.contains(text::NOTHING_WAITS), "{home}");
    let seq = w.approvals().await[0]["seq"].as_i64().unwrap();
    assert_eq!(w.approvals().await[0]["looks"], json!(["say_hello"]));
    post(&w.anna, &format!("/approvals/{seq}/allow"), &[("back", &w.talk()), ("label", "Approve"), ("looks", "1")])
        .await;
    assert_eq!(w.at_any_time(), ["say_hello"]);
    let html = w.says(&w.anna, &w.talk(), "You approved for Ben, at any time: Say hello.").await;
    assert!(!html.contains("help"), "{html}");

    // Ben presses nothing but "Do it", and the page goes to the row.
    let html = w.says(&w.ben, &w.work(), r#"id="do-diagnose-say_hello""#).await;
    assert!(html.contains(text::AT_ANY_TIME), "{html}");
    assert_eq!(order(&html), ["may", "write"], "what can be done comes first");
    assert!(html.contains(text::SOMETHING_NEW), "and leads to the question");
    // While a program writes, and with what it wrote, the new thing is on top.
    let html = w.ben_does("new/write", &[("program", "claude"), ("words", "Say hello.")]).await;
    assert_eq!(order(&html), ["write", "may"], "{html}");
    assert!(!html.contains(text::SOMETHING_NEW), "{html}");
    // The stand-in uses a short name that is taken: that is said on top too.
    assert_eq!(order(&w.wrote().await), ["write", "may"]);
    let html = w.ben_does("do", &[("agent", "diagnose"), ("op", "say_hello")]).await;
    assert!(html.contains("work#do-diagnose-say_hello"), "{html}");
    w.says(&w.ben, &w.work(), "hello from anna").await;
    // Klopf's own question what Ben may do is no line of Anna's conversation.
    let html = w.says(&w.anna, &w.talk(), "hello from anna").await;
    assert!(!html.contains("what Ben may run here") && !html.contains("ran: help"), "{html}");

    // Given back: at once, with a line at Anna's, and the program leaves Ben's computer.
    assert!(w.program("say_hello").exists());
    let html = w.ben_does("give-back", &[("tool", "say_hello")]).await;
    assert!(html.contains("Given back: Say hello."), "{html}");
    assert!(!html.contains(r#"id="do-diagnose-say_hello""#), "no Do it any more: {html}");
    assert!(eventually(15, || w.toolbox().is_empty() && w.at_any_time().is_empty()).await);
    w.says(&w.anna, &w.talk(), "Ben gave back: Say hello.").await;
    assert!(w.approvals().await.is_empty(), "Anna was not asked");
    assert!(eventually(15, || !w.program("say_hello").exists()).await, "the program is still there");
    let html = w.says(&w.ben, &w.work(), "Nothing yet.").await;
    assert!(!html.contains(text::DO_IT), "{html}");
    assert_eq!(order(&html), ["write", "may"], "nothing to do yet: the question first");
}

/// What changes something works only in a task: the draft adds it by itself, both go out in
/// one request, and the end of the task gives its things back with it.
#[tokio::test]
async fn a_change_brings_its_task_and_goes_with_it() {
    let w = world().await;
    w.claude(&thing("touch_note", "change", "Write a note", "#!/bin/sh\necho written\n"));
    let html = w.write("Write a note\nfor me.").await;
    assert_eq!(order(&html), ["draft", "write", "may"]);
    let task = w.draft().task.expect("the draft adds a task");
    assert_eq!((task.name.as_str(), task.days, task.purpose.as_str()), ("touch-note", Some(3), "Write a note for me."));
    assert_eq!(task.ops.iter().map(|o| o.tool.as_str()).collect::<Vec<_>>(), ["touch_note"]);
    assert!(html.contains("A new task: touch-note, for 3 days"), "{html}");
    assert!(html.contains(text::TASK_ADDED) && html.contains("Anna reads: “Write a note for me.”"), "{html}");

    // The task goes with the thing, and comes back with it.
    w.ben_does("new/remove", &[("part", "tool:touch_note")]).await;
    assert!(w.draft().is_empty(), "{:?}", w.draft());
    w.write("Write a note for me.").await;
    // Throwing the draft away asks first.
    let html = w.ben_does("new/discard", &[]).await;
    assert!(html.contains(text::THROW_AWAY_ASK) && !w.draft().is_empty(), "{html}");
    let html = w.ben_does("new/discard", &[("step", "do")]).await;
    assert!(html.contains(text::DRAFT_THROWN_AWAY) && w.draft().is_empty(), "{html}");
    w.write("Write a note for me.").await;

    w.ben_does("new/send", &[]).await;
    let html = w.says(&w.anna, &w.talk(), "Ben would like to work on this computer for 3 days.").await;
    assert!(!html.contains(r#"name="looks""#), "never for what changes: {html}");
    let a = w.approvals().await;
    assert_eq!(a.len(), 1, "one request: {a:?}");
    assert!(a[0]["looks"].is_null(), "{a:?}");
    let seq = a[0]["seq"].as_i64().unwrap();
    let allow = format!("/approvals/{seq}/allow");
    // Nor when someone sends the choice anyway.
    let (status, body) = api(&w.anna, Method::POST, &allow, Some(json!({ "changes": "now", "looks": true }))).await;
    assert_ne!(status, StatusCode::OK, "{body}");
    let (status, body) = api(&w.anna, Method::POST, &allow, Some(json!({ "changes": "now" }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(w.at_any_time().is_empty());
    let html = w.says(&w.anna, &w.talk(), "You approved the task “touch-note”; its changes run right away.").await;
    assert!(html.contains("Ben proposed the task “touch-note”."), "{html}");

    let html = w.says(&w.ben, &w.work(), r#"id="do-ben-touch-note-touch_note""#).await;
    assert!(html.contains(text::DO_IT), "{html}");
    w.ben_does("do", &[("agent", "ben-touch-note"), ("op", "touch_note")]).await;
    w.says(&w.ben, &w.work(), "written").await;

    // The end, with its thing: two clicks, and nothing for Anna to decide.
    let html = w.ben_does("end", &[("task", "touch-note")]).await;
    assert!(html.contains("Give back what only this task uses: Write a note"), "{html}");
    w.ben_does("end", &[("task", "touch-note"), ("step", "do"), ("things", "1")]).await;
    assert!(eventually(15, || w.toolbox().is_empty()).await, "{:?}", w.toolbox());
    assert!(w.approvals().await.is_empty());
    assert!(eventually(15, || !w.program("touch_note").exists()).await);
    w.says(&w.anna, &w.talk(), "Ben gave back: Write a note.").await;
    w.says(&w.ben, &w.work(), "Nothing yet.").await;

    // A task of that name stays in Anna's records: the next one gets another name.
    w.write("Write a note for me.").await;
    assert_eq!(w.draft().task.unwrap().name, "touch-note-2");
    // Without the tick the things stay approved, and the page says what they lack.
    w.ben_does("new/send", &[]).await;
    w.says(&w.anna, &w.talk(), "The task is called “touch-note-2”.").await;
    let seq = w.approvals().await[0]["seq"].as_i64().unwrap();
    api(&w.anna, Method::POST, &format!("/approvals/{seq}/allow"), Some(json!({ "changes": "now" }))).await;
    w.says(&w.ben, &w.work(), r#"id="task-touch-note-2""#).await;
    w.ben_does("end", &[("task", "touch-note-2"), ("step", "do")]).await;
    let html = w.says(&w.ben, &w.work(), text::APPROVED_IDLE).await;
    assert!(html.contains("touch-note-2 ended.") && html.contains(text::ASK_FOR_A_TASK), "{html}");
    w.ben_does("new/with-task", &[("tool", "touch_note")]).await;
    let d = w.draft();
    assert!(d.tools.is_empty() && d.task.unwrap().name == "touch-note-3", "only the task is new");

    // Anna takes it away on her sheet; it asks once more.
    let sheet = format!("{}/take-away", w.talk());
    let html = post(&w.anna, &sheet, &[("page", "sheet"), ("tool", "touch_note")]).await;
    assert!(html.contains("Take this away: Write a note?"), "{html}");
    let html = post(&w.anna, &sheet, &[("page", "sheet"), ("tool", "touch_note"), ("step", "do")]).await;
    assert!(html.contains("Taken away.") && w.toolbox().is_empty(), "{html}");
    w.says(&w.anna, &w.talk(), "You took away from Ben: Write a note.").await;
}

/// "What should be different?": the program gets its own thing back and replaces it. Only a
/// thing an AI program wrote for this draft: what Anna's computer told is Anna's text.
#[tokio::test]
async fn the_ai_changes_a_thing_it_wrote() {
    let w = world().await;
    w.claude(&thing("say_hello", "read", "Say hello", "#!/bin/sh\necho hello\n"));
    let html = w.write("Say hello.").await;
    assert!(html.contains(text::IMPROVE_WORDS), "{html}");

    // Without words nothing starts.
    let html = w.ben_does("new/improve", &[("program", "claude"), ("tool", "say_hello"), ("words", " ")]).await;
    assert!(html.contains(text::IMPROVE_NEEDS_WORDS), "{html}");

    // It now writes a note as well: the same thing, and with it a task.
    w.claude(&thing("other_name", "change", "Say hello and note it", "#!/bin/sh\necho hello again\n"));
    let improve = [("program", "claude"), ("tool", "say_hello"), ("words", "Note it in a file too.")];
    let html = w.ben_does("new/improve", &improve).await;
    assert!(html.contains("work#draft-say_hello"), "{html}");
    let html = w.wrote().await;
    assert!(w.asked().contains("What should be different: Note it in a file too."), "{}", w.asked());
    assert!(w.asked().contains("echo hello") && w.asked().contains("say_hello"), "{}", w.asked());
    assert!(html.contains("Claude Code changed it. Read it before you send it."), "{html}");
    assert!(html.contains("From your words: “Say hello. → Note it in a file too.”"), "{html}");
    let d = w.draft();
    assert_eq!(d.tools.len(), 1, "replaced, not added");
    assert_eq!((d.tools[0].name.as_str(), d.tools[0].label.as_str()), ("say_hello", "Say hello and note it"));
    assert_eq!(d.tools[0].source.as_deref(), Some("written-here/say_hello"));
    assert_eq!(d.texts["say_hello"], "#!/bin/sh\necho hello again\n");
    assert_eq!(d.task.unwrap().ops[0].tool, "say_hello");

    // "That is nothing a thing can do" is an answer: whole, not an error, and nothing changes.
    let why = "A thing runs when it is called and ends. ".repeat(12);
    w.claude(&json!({ "things": [], "note": why }));
    w.ben_does("new/improve", &[("program", "claude"), ("tool", "say_hello"), ("words", "Watch it.")]).await;
    let html = w.wrote().await;
    assert!(html.contains(&format!("Claude Code wrote nothing: {}", why.trim())), "{html}");
    assert!(html.contains(r#"class="feedback said""#) && !html.contains("did not fit"), "{html}");
    assert!(html.contains(">Watch it.</textarea>"), "the words stay: {html}");
    assert_eq!(w.draft().tools[0].label, "Say hello and note it");
    let run = w.ben.shared().store.all_writes(1).unwrap().remove(0);
    assert_eq!((run.result.as_deref(), run.things), (Some("ok"), 0));

    // A thing Ben wrote by hand, or one Anna's computer told of, goes to no program.
    let by_hand = [("label", "Show the uptime"), ("kind", "read"), ("name", "Show Uptime"), ("run", "/usr/bin/uptime")];
    let html = w.ben_does("new/thing", &by_hand).await;
    assert!(w.draft().tools.iter().any(|t| t.name == "show_uptime"), "{html}");
    assert!(!html.contains(r#"id="improve-show_uptime""#), "{html}");
    let before = w.asked();
    w.ben_does("new/improve", &[("program", "claude"), ("tool", "show_uptime"), ("words", "Shorter.")]).await;
    assert!(writing::idle(w.ben.shared()) && w.asked() == before, "nothing was started");
}

/// The way without a browser: `klopf allow <n> --looks`.
#[tokio::test]
async fn the_choice_is_in_the_command_too() {
    let w = world().await;
    w.claude(&thing("say_hello", "read", "Say hello", "#!/bin/sh\necho hello\n"));
    w.write("Say hello.").await;
    w.ben_does("new/send", &[]).await;
    w.says(&w.anna, &w.talk(), "Ben would like these tools:").await;
    let run = |args: Vec<String>| {
        // With the port of this daemon: without it the command would reach the Klopf that
        // runs on this computer.
        let (dir, port) = (w.anna.dir.path().to_owned(), w.anna.http_port().to_string());
        async move {
            let out = tokio::process::Command::new(env!("CARGO_BIN_EXE_klopf"))
                .arg("--data-dir")
                .arg(&dir)
                .arg("--port")
                .arg(port)
                .env("HOME", &dir)
                .env_remove("KLOPF_DATA_DIR")
                .env_remove("KLOPF_PORT")
                .args(args)
                .output()
                .await
                .unwrap();
            (
                out.status.success(),
                String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr),
            )
        }
    };
    let (ok, said) = run(vec!["approvals".into()]).await;
    assert!(ok && said.contains("--looks") && said.contains("say_hello"), "{said}");
    let seq = w.approvals().await[0]["seq"].to_string();
    let (ok, said) = run(vec!["allow".into(), seq, "--looks".into()]).await;
    assert!(ok, "{said}");
    assert_eq!(w.at_any_time(), ["say_hello"]);
}

/// On a phone the list of contacts is a page of its own, and every other page leads there.
#[tokio::test]
async fn the_list_of_contacts_is_a_page_for_a_phone() {
    let w = world().await;
    let (status, html) = page(&w.ben, "/people").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("app--people") && html.contains(r#"class="side-row""#), "{html}");
    assert!(!html.contains(r#"class="to-people""#), "{html}");
    let (_, html) = page(&w.ben, &w.work()).await;
    assert!(html.contains(r#"<p class="to-people"><a href="/people">All contacts"#), "{html}");
}
