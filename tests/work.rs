//! SPEC-UI, U7: the person works on a contact's computer without an agent. Ben has no
//! agent; Anna lets Ben propose tasks. Ben sends a thing to do with a program and a task,
//! Anna approves, Ben does it with a value and reads the output, changes the task, and
//! ends it. None of it is a note, and no agent or API call can send as the person.

mod common;

use std::{collections::BTreeMap, path::PathBuf, time::Duration};

use common::*;
use klopf::{
    daemon::work::{self, CallOutcome, Draft, TaskState},
    proto::msg::now,
    store::GrantDirection,
    tasks::{proposal::TaskPart, toolbox::Tool},
};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

const CERT_EXPIRY: &str = "#!/bin/sh\necho \"$1 2027-03-01\"\n";

pub struct World {
    pub ben: TestDaemon,
    pub anna: TestDaemon,
    _base: tempfile::TempDir,
    pub tools: PathBuf,
}

pub async fn world() -> World {
    let w = linked().await;
    let anna_id = w.anna.id().to_string();
    std::fs::create_dir_all(&w.tools).unwrap();
    std::fs::write(w.tools.join("cert-expiry.sh"), CERT_EXPIRY).unwrap();
    // Ben shares the folder in person, with Anna's Klopf for tasks.
    let body = json!({
        "contact": anna_id, "agent": "_person", "toAgent": "tasks", "label": "tools",
        "path": w.tools.to_string_lossy(), "expires": null, "exceptions": [],
    });
    let (status, created) = api(&w.ben, Method::POST, "/grants", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let arrived = || !w.anna.shared().store.grants(GrantDirection::Received, None).unwrap().is_empty();
    assert!(eventually(5, arrived).await, "the grant did not arrive");
    w
}

/// Ben and Anna, linked and verified; Anna lets Ben propose. Ben shares nothing yet.
pub async fn linked() -> World {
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

    let base = tempfile::Builder::new().prefix("klopf-work").tempdir().unwrap();
    let tools = base.path().canonicalize().unwrap().join("tools");
    World { ben, anna, _base: base, tools }
}

pub fn cert_expiry() -> Tool {
    serde_json::from_value(json!({
        "name": "cert_expiry", "kind": "read", "label": "Read when the certificate of {domain} expires",
        "source": "tools/cert-expiry.sh", "run": ["/bin/sh", "{program}", "{domain}"],
        "params": { "domain": { "type": "word", "max_len": 253 } } }))
    .unwrap()
}

pub fn task_part(name: &str) -> TaskPart {
    serde_json::from_value(json!({
        "name": name, "purpose": "PROJ-123: the certificate of shop.example.", "days": 3,
        "ops": [{ "tool": "cert_expiry" }],
    }))
    .unwrap()
}

pub async fn waiting(d: &TestDaemon, kind: &str) -> Value {
    for _ in 0..75 {
        let (_, body) = api(d, Method::GET, "/approvals", None).await;
        if let Some(a) = body.as_array().unwrap().iter().find(|a| a["kind"] == kind) {
            return a.clone();
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("nothing of kind {kind} waits");
}

#[tokio::test]
async fn the_person_proposes_does_changes_and_ends_a_task_without_an_agent() {
    let w = world().await;
    let ben = w.ben.shared();
    let anna_id = w.anna.id().to_string();
    let anna = ben.store.contact(&anna_id).unwrap().unwrap();

    // No agent and no API call sends as the person.
    let body = json!({ "from": "_person", "contact": "Anna", "proposal": { "tools": [cert_expiry()] } });
    let (status, answer) = api(&w.ben, Method::POST, "/tasks/propose", Some(body)).await;
    assert_ne!(status, StatusCode::OK, "{answer}");
    let body = json!({ "from": "_person", "to": format!("{anna_id}/diagnose"), "op": "help", "params": {} });
    let (status, answer) = api(&w.ben, Method::POST, "/tasks/call", Some(body)).await;
    assert_ne!(status, StatusCode::OK, "{answer}");
    assert!(ben.store.person_requests(&anna_id, "tasks").unwrap().is_empty());

    // The draft: a thing to do with a program, and a task. It survives until sent.
    let draft = Draft { tools: vec![cert_expiry()], task: Some(task_part("proj-123")), ..Default::default() };
    work::save_draft(ben, &anna_id, &draft).unwrap();
    assert_eq!(work::draft(ben, &anna_id).unwrap(), draft);
    work::send_draft(ben, &anna).unwrap().unwrap();
    assert!(work::draft(ben, &anna_id).unwrap().is_empty(), "what went out leaves the draft");
    let asked = work::tasks(ben, &anna_id).unwrap();
    assert_eq!((asked.len(), asked[0].state), (1, TaskState::Asked));

    // Anna approves it as any task: the program came from Ben's own share.
    let p = waiting(&w.anna, "proposal").await;
    assert_eq!(p["text"], "Ben would like for 3 days:", "{p}");
    let (status, body) =
        api(&w.anna, Method::POST, &format!("/approvals/{}/allow", p["seq"]), Some(json!({ "changes": "ask" }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let running = || work::tasks(ben, &anna_id).unwrap().first().is_some_and(|t| t.state == TaskState::Running);
    assert!(eventually(15, running).await, "{:?}", work::tasks(ben, &anna_id).unwrap());
    let t = work::tasks(ben, &anna_id).unwrap().remove(0);
    let agent = t.agent.clone().expect("the agent to call");
    assert!(t.ends_at.is_some());
    assert!(work::known_tools(ben, &anna_id).unwrap().contains_key("cert_expiry"));

    // Ben does it with a value, and reads what the program printed.
    let values = BTreeMap::from([("domain".to_owned(), json!("shop.example"))]);
    work::call(ben, &anna, &agent, "cert_expiry", &values).unwrap().unwrap();
    let answered = || work::calls(ben, &anna_id).unwrap().last().is_some_and(|c| c.outcome.is_some());
    assert!(eventually(15, answered).await);
    let c = work::calls(ben, &anna_id).unwrap().pop().unwrap();
    let Some(CallOutcome::Answered(a)) = c.outcome else { panic!("{c:?}") };
    assert!(a.ok, "{a:?}");
    assert_eq!(a.output.as_deref().map(str::trim), Some("shop.example 2027-03-01"));
    assert_eq!(c.values["domain"], "shop.example");

    // The toolbox, asked again.
    work::ask_toolbox(ben, &anna).unwrap().unwrap();
    assert!(eventually(15, || work::toolbox(ben, &anna_id).unwrap().is_some()).await);
    let (_, tools) = work::toolbox(ben, &anna_id).unwrap().unwrap();
    assert_eq!(tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["cert_expiry"]);

    // A change: the value fixed for good, and a day more.
    let mut change = task_part("proj-123");
    change.ops[0].fix.insert("domain".into(), json!("shop.example"));
    change.days = Some(1);
    change.purpose = String::new();
    work::save_draft(ben, &anna_id, &Draft { change: Some(change), ..Default::default() }).unwrap();
    work::send_draft(ben, &anna).unwrap().unwrap();
    let p = waiting(&w.anna, "proposal").await;
    assert_eq!(p["text"], "Ben would like to change the task proj-123, and 1 day more:", "{p}");
    let (status, body) = api(&w.anna, Method::POST, &format!("/approvals/{}/allow", p["seq"]), Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let fixed = || {
        work::tasks(ben, &anna_id)
            .unwrap()
            .first()
            .is_some_and(|t| t.ops[0].fix.get("domain") == Some(&json!("shop.example")))
    };
    assert!(eventually(15, fixed).await, "{:?}", work::tasks(ben, &anna_id).unwrap());
    assert!(work::tasks(ben, &anna_id).unwrap()[0].ends_at > t.ends_at, "a day more");

    // The end.
    work::end(ben, &anna, "proj-123").unwrap().unwrap_or_else(|e| panic!("{e}"));
    let ended = || work::tasks(ben, &anna_id).unwrap().first().is_some_and(|t| t.state == TaskState::Ended);
    assert!(eventually(15, ended).await);

    // None of it is a note: no new words from Anna, nothing counted.
    assert!(ben.store.person_notes(&anna_id, "2000-01-01T00:00:00Z").unwrap().is_empty());
    assert_eq!(ben.store.person_notes_after(&anna_id, "2000-01-01T00:00:00Z", 0).unwrap().0, 0);
}

/// The visible words of a page, without its markup.
fn words(html: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for ch in html.chars() {
        match ch {
            '<' => inside = true,
            '>' => {
                inside = false;
                out.push(' ');
            }
            c if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

async fn form(w: &World, path: &str, fields: &[(&str, &str)]) -> String {
    let token = w.ben.shared().token().to_owned();
    let mut all = vec![("token", token.as_str())];
    all.extend_from_slice(fields);
    let (status, html) = post_form(&w.ben, path, &all).await;
    assert_eq!(status, StatusCode::OK, "{path}: {html}");
    html
}

/// A page once it says `what`, after the contact's computer answered.
async fn page_with(w: &World, path: &str, what: &str) -> String {
    for _ in 0..75 {
        let (_, html) = page(&w.ben, path).await;
        if html.contains(what) {
            return html;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("{path} never said {what}: {}", page(&w.ben, path).await.1);
}

#[tokio::test]
async fn the_portal_alone_goes_through_the_operator_side_of_the_acceptance_test() {
    let w = world().await;
    let anna_id = w.anna.id().to_string();
    let work = format!("/contacts/{anna_id}/work");
    let new = format!("{work}/new");

    // Ben's conversation offers it once Anna's computer shows that Ben may propose.
    let html = page_with(&w, &work, "What should Anna&#39;s computer do?").await;
    assert!(html.contains("On Anna&#39;s computer"), "{html}");
    page_with(&w, &format!("/contacts/{anna_id}"), "Work on Anna").await;

    // A new thing to do with Ben's own program: the values are asked for first.
    let thing = [
        ("label", "Read when the certificate of {domain} expires"),
        ("kind", "read"),
        ("name", "cert_expiry"),
        ("run", "/bin/sh\n{program}\n{domain}"),
        ("folder", "tools"),
        ("file", "cert-expiry.sh"),
    ];
    let one_line = [("label", "Lists the folder above"), ("kind", "read"), ("name", "list_up"), ("run", "/bin/ls ../")];
    let html = form(&w, &format!("{new}/thing"), &one_line).await;
    assert!(html.contains("the program alone on the first: /bin/ls, then ../."), "{html}");
    let html = form(&w, &format!("{new}/thing"), &thing).await;
    assert!(html.contains("Say below what each value may be."), "{html}");
    assert!(html.contains(r#"name="kind-domain""#));
    let mut with_kind = thing.to_vec();
    with_kind.push(("kind-domain", "word"));
    with_kind.push(("len-domain", "253"));
    let html = form(&w, &format!("{new}/thing"), &with_kind).await;
    assert!(html.contains("Added to the draft."), "{html}");

    // A task with it; a bad name is told in plain words.
    let task = [("name", "§"), ("purpose", "PROJ-9: the certificate."), ("days", "2"), ("op-cert_expiry", "1")];
    let html = form(&w, &format!("{new}/task"), &task).await;
    assert!(html.contains("The name: lowercase letters"), "{html}");
    let mut task = task.to_vec();
    // A name that nearly fits is made to fit.
    task[0] = ("name", "Proj 9");
    let html = form(&w, &format!("{new}/task"), &task).await;
    assert!(html.contains("A new task: proj-9, for 2 days"), "{html}");
    let draft = words(&html);
    for word in ["toolbox", "diagnos", "amendment", "operation", "agent", "proposal"] {
        assert!(!draft.to_lowercase().contains(word), "the draft says {word}: {draft}");
    }

    // Sent; Anna approves as any task.
    let html = form(&w, &format!("{new}/send"), &[]).await;
    assert!(html.contains("Sent to Anna."), "{html}");
    let p = waiting(&w.anna, "proposal").await;
    let (status, body) =
        api(&w.anna, Method::POST, &format!("/approvals/{}/allow", p["seq"]), Some(json!({ "changes": "now" }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let html = page_with(&w, &work, "Until ").await;
    let shown = words(&html);
    for word in ["toolbox", "diagnos", "amendment", "operation", "agent", "proposal"] {
        assert!(!shown.to_lowercase().contains(word), "the page says {word}: {shown}");
    }

    // "Do it": a wrong value is told before anything is sent, then the output comes back.
    let agent = klopf::daemon::work::tasks(w.ben.shared(), &anna_id).unwrap()[0].agent.clone().unwrap();
    let html = form(&w, &format!("{work}/do"), &[("agent", &agent), ("op", "cert_expiry"), ("v-domain", "-x")]).await;
    assert!(html.contains("domain must be a word"), "{html}");
    let html =
        form(&w, &format!("{work}/do"), &[("agent", &agent), ("op", "cert_expiry"), ("v-domain", "shop.example")])
            .await;
    assert!(html.contains("Waits for Anna&#39;s computer, or for Anna&#39;s OK."), "the row says it: {html}");
    assert!(html.contains(&format!("#do-{agent}-cert_expiry")) && html.contains("data-live"), "{html}");
    page_with(&w, &work, "shop.example 2027-03-01").await;
    let talk =
        page_with(&w, &format!("/contacts/{anna_id}"), "Read when the certificate of shop.example expires. Done.")
            .await;
    assert!(talk.contains("You asked to work on Anna"), "{talk}");
    assert!(talk.contains("Anna approved proj-9 until"), "{talk}");
    assert!(talk.contains("approved the new thing to do") || talk.contains("Anna approved proj-9"), "{talk}");

    // A change: the domain fixed for good, and one day more.
    let (_, html) = page(&w.ben, &format!("{new}?change=proj-9")).await;
    assert!(html.contains("Change proj-9") && html.contains("Cancel"), "{html}");
    assert!(work::draft(w.ben.shared(), &anna_id).unwrap().is_empty(), "nothing is kept before it is saved");
    let html = form(
        &w,
        &format!("{new}/change"),
        &[("task", "proj-9"), ("days", "1"), ("op-cert_expiry", "1"), ("fix-cert_expiry-domain", "shop.example")],
    )
    .await;
    assert!(html.contains("Change proj-9, and 1 day more"), "{html}");
    form(&w, &format!("{new}/send"), &[]).await;
    let p = waiting(&w.anna, "proposal").await;
    let (status, body) = api(&w.anna, Method::POST, &format!("/approvals/{}/allow", p["seq"]), Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    page_with(&w, &format!("/contacts/{anna_id}"), "You asked Anna to change proj-9.").await;
    let fixed = || {
        klopf::daemon::work::tasks(w.ben.shared(), &anna_id).unwrap()[0].ops[0].fix.get("domain")
            == Some(&json!("shop.example"))
    };
    assert!(eventually(15, fixed).await);

    // A thing a running task uses cannot be given back yet.
    let (_, html) = page(&w.ben, &work).await;
    assert!(!html.contains("Give back"), "{html}");

    // The end asks once more, and offers to give back what only this task uses.
    let html = form(&w, &format!("{work}/end"), &[("task", "proj-9")]).await;
    assert!(html.contains("End proj-9 on Anna"), "{html}");
    assert!(html.contains(r#"name="things" value="1" checked"#), "{html}");
    assert!(!html.contains("data-live"), "nothing moves under a question: {html}");
    form(&w, &format!("{work}/end"), &[("task", "proj-9"), ("step", "do")]).await;
    page_with(&w, &work, "proj-9 ended.").await;
    page_with(&w, &format!("/contacts/{anna_id}"), "You ended proj-9.").await;

    // A thing Anna approved is changed from the form it was made with.
    let (_, html) = page(&w.ben, &format!("{new}?edit=cert_expiry")).await;
    assert!(html.contains("Change a thing you may do"), "{html}");
    assert!(html.contains(r#"value="cert_expiry" maxlength="32""#) && html.contains(" readonly>"), "{html}");
    assert!(html.contains(r#"value="cert-expiry.sh""#) && html.contains(r#"value="253""#), "{html}");
    let changed = [
        ("edit", "cert_expiry"),
        ("label", "Read when the certificate of {domain} runs out"),
        ("kind", "read"),
        ("name", "cert_expiry"),
        ("run", "/bin/sh\n{program}\n{domain}"),
        ("folder", "tools"),
        ("file", "cert-expiry.sh"),
        ("kind-domain", "word"),
        ("len-domain", "253"),
    ];
    let html = form(&w, &format!("{new}/thing"), &changed).await;
    assert!(html.contains("A new version of a thing you may do"), "{html}");
    form(&w, &format!("{new}/send"), &[]).await;
    let p = waiting(&w.anna, "proposal").await;
    let (status, body) = api(&w.anna, Method::POST, &format!("/approvals/{}/allow", p["seq"]), Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // The new version itself, not its line under "Waits at Anna".
    let new_one = || {
        let known = klopf::daemon::work::known_tools(w.ben.shared(), &anna_id).unwrap();
        known.get("cert_expiry").is_some_and(|t| t.label.ends_with("runs out"))
    };
    assert!(eventually(15, new_one).await);

    // And given back: Anna is not asked.
    let html = form(&w, &format!("{work}/give-back"), &[("tool", "cert_expiry")]).await;
    assert!(html.contains("Given back: Read when the certificate of ‹domain› runs out."), "{html}");
    page_with(&w, &work, "Nothing yet.").await;
    page_with(&w, &format!("/contacts/{anna_id}"), "You gave back to Anna: Read when the certificate of").await;
    let gone = || klopf::daemon::work::known_tools(w.ben.shared(), &anna_id).unwrap().is_empty();
    assert!(eventually(15, gone).await);

    // None of it counts as new words from Anna.
    let (_, home) = page(&w.ben, "/").await;
    assert!(!home.contains("wrote to you"), "{home}");
}

/// SPEC-WRITE, "Program text in the form": Ben shares no folder. He writes the program in
/// the form; it stays in the draft until he sends it, then lies in Klopf's own folder, which
/// Klopf shares with Anna's computer for tasks. Anna approves, and Ben's call runs it.
#[tokio::test]
async fn a_program_written_in_the_form_needs_no_shared_folder() {
    use std::os::unix::fs::PermissionsExt;

    let w = linked().await;
    let ben = w.ben.shared();
    let anna_id = w.anna.id().to_string();
    let work = format!("/contacts/{anna_id}/work");
    let new = format!("{work}/new");
    let folder = ben.data_dir.join("written").join(&anna_id);
    let given = || ben.store.grants(GrantDirection::Given, Some(&anna_id)).unwrap();

    let html = page_with(&w, &new, "A new thing to do").await;
    assert!(html.contains(r#"<option value="written-here">Written here</option>"#), "{html}");

    // The text is needed, and a line of the command for it.
    let mut thing = vec![
        ("label", "Greet {who}"),
        ("kind", "read"),
        ("name", "greet"),
        ("run", "/bin/sh\n{program}\n{who}"),
        ("folder", "written-here"),
        ("kind-who", "word"),
    ];
    let html = form(&w, &format!("{new}/thing"), &thing).await;
    assert!(html.contains("Write the program, or choose"), "{html}");
    let mut no_line = thing.clone();
    no_line[3] = ("run", "/bin/echo\n{who}");
    no_line.push(("text", "echo hi"));
    let html = form(&w, &format!("{new}/thing"), &no_line).await;
    assert!(html.contains("put it on a line of the command"), "{html}");

    // Saved: the text is in the draft, with plain line ends. Nothing is shared or written yet.
    thing.push(("text", "#!/bin/sh\r\necho \"hello $1\""));
    let html = form(&w, &format!("{new}/thing"), &thing).await;
    assert!(html.contains("Added to the draft."), "{html}");
    assert!(html.contains("runs the program you wrote here"), "{html}");
    assert!(html.contains("echo &quot;hello $1&quot;"), "the draft shows the text: {html}");
    let d = work::draft(ben, &anna_id).unwrap();
    assert_eq!(d.tools[0].source.as_deref(), Some("written-here/greet"));
    assert_eq!(d.texts["greet"], "#!/bin/sh\necho \"hello $1\"\n");
    assert!(given().is_empty() && !folder.exists(), "nothing leaves the draft before it is sent");

    // "Change" opens the form with the text; saving it again replaces it.
    let (_, html) = page(&w.ben, &format!("{new}?edit=greet")).await;
    assert!(html.contains(r#"<option value="written-here" selected>"#), "{html}");
    assert!(html.contains("echo &quot;hello $1&quot;\n</textarea>"), "{html}");
    thing.pop();
    thing.push(("text", "#!/bin/sh\necho \"hello, $1\"\n"));
    form(&w, &format!("{new}/thing"), &thing).await;
    let d = work::draft(ben, &anna_id).unwrap();
    assert_eq!((d.tools.len(), d.texts["greet"].as_str()), (1, "#!/bin/sh\necho \"hello, $1\"\n"));

    // A task with it, and off it goes: the file, and the share for Anna's tasks alone.
    let task = [("name", "hello"), ("purpose", "A greeting."), ("days", "1"), ("op-greet", "1")];
    let html = form(&w, &format!("{new}/task"), &task).await;
    assert!(html.contains("A new task: hello, for 1 day"), "{html}");
    let html = form(&w, &format!("{new}/send"), &[]).await;
    assert!(html.contains("Sent to Anna."), "{html}");
    assert!(work::draft(ben, &anna_id).unwrap().is_empty());
    assert!(work::draft(ben, &anna_id).unwrap().texts.is_empty());
    let file = folder.join("greet");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "#!/bin/sh\necho \"hello, $1\"\n");
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
    let g = given();
    assert_eq!(g.len(), 1, "{g:?}");
    assert_eq!(
        (g[0].own_agent.as_str(), g[0].peer_agent.as_str(), g[0].label.as_str()),
        ("_person", "tasks", "written-here")
    );
    assert_eq!(g[0].expires_at, None);
    assert_eq!(g[0].path.as_deref(), folder.canonicalize().unwrap().to_str());

    // Anna sees the program and approves; Ben does it.
    let p = waiting(&w.anna, "proposal").await;
    let (status, body) =
        api(&w.anna, Method::POST, &format!("/approvals/{}/allow", p["seq"]), Some(json!({ "changes": "now" }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    page_with(&w, &work, "Until ").await;
    let agent = work::tasks(ben, &anna_id).unwrap()[0].agent.clone().unwrap();
    form(&w, &format!("{work}/do"), &[("agent", &agent), ("op", "greet"), ("v-who", "anna")]).await;
    page_with(&w, &work, "hello, anna").await;

    // "Change" on the approved thing shows what went out. A second send makes no second share.
    let (_, html) = page(&w.ben, &format!("{new}?edit=greet")).await;
    assert!(html.contains("echo &quot;hello, $1&quot;\n</textarea>"), "{html}");
    thing.pop();
    thing.push(("text", "#!/bin/sh\necho \"good day, $1\"\n"));
    thing.push(("edit", "greet"));
    form(&w, &format!("{new}/thing"), &thing).await;
    let html = form(&w, &format!("{new}/send"), &[]).await;
    assert!(html.contains("Sent to Anna."), "{html}");
    assert_eq!(given().len(), 1);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "#!/bin/sh\necho \"good day, $1\"\n");
    waiting(&w.anna, "proposal").await;

    // The name of the share is Klopf's.
    std::fs::create_dir_all(&w.tools).unwrap();
    let body = json!({
        "contact": anna_id, "agent": "_person", "toAgent": "tasks", "label": "written-here",
        "path": w.tools.to_string_lossy(), "expires": null, "exceptions": [],
    });
    let (status, answer) = api(&w.ben, Method::POST, "/grants", Some(body)).await;
    assert_ne!(status, StatusCode::CREATED, "{answer}");
    assert!(answer.to_string().contains("Klopf uses the name written-here"), "{answer}");

    // The folder goes with the contact.
    assert!(klopf::daemon::linking::remove_contact(ben, &anna_id).unwrap());
    assert!(!folder.exists());
    assert!(given().is_empty());
}

/// A proposal can arrive before the share that brings its program: the share travels on its
/// own. Anna's Klopf then waits for it instead of refusing.
#[tokio::test]
async fn a_proposal_waits_for_the_share_that_brings_its_program() {
    let w = linked().await;
    let ben = w.ben.shared();
    let anna_id = w.anna.id().to_string();
    let anna = ben.store.contact(&anna_id).unwrap().unwrap();

    let mut greet: Tool = serde_json::from_value(json!({
        "name": "greet", "kind": "read", "label": "Greet", "source": "written-here/greet",
        "run": ["/bin/sh", "{program}"] }))
    .unwrap();
    let text = "#!/bin/sh\necho hello\n";
    let texts = BTreeMap::from([("greet", text)]);
    // The share is made here, and Anna's Klopf is not told of it.
    assert!(klopf::daemon::written::put(ben, &anna, &texts).unwrap().unwrap().is_some());
    greet.sha256 = None;
    work::save_draft(ben, &anna_id, &Draft { tools: vec![greet], ..Default::default() }).unwrap();
    work::send_draft(ben, &anna).unwrap().unwrap();

    let p = waiting(&w.anna, "proposal").await;
    assert!(p.to_string().contains("Greet"), "{p}");
}

#[tokio::test]
async fn a_contact_who_does_not_let_the_person_propose_shows_no_work() {
    let (ben, anna, _lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Server");
    link_by_invite(&ben, &anna).await;
    let anna_id = anna.id().to_string();
    ben.shared().store.set_verified(&anna_id, &now()).unwrap();
    anna.shared().store.set_verified(&ben.id().to_string(), &now()).unwrap();
    let work = format!("/contacts/{anna_id}/work");
    for _ in 0..50 {
        let (_, html) = page(&ben, &work).await;
        if html.contains("has not let you propose tasks") {
            let (_, talk) = page(&ben, &format!("/contacts/{anna_id}")).await;
            assert!(!talk.contains("Work on Anna"), "{talk}");
            // The sheet says why.
            let (_, sheet) = page(&ben, &format!("/contacts/{anna_id}/sheet")).await;
            assert!(sheet.contains("has not let you propose tasks"), "{sheet}");
            // A form posted anyway sends nothing.
            let token = ben.shared().token().to_owned();
            post_form(&ben, &format!("{work}/toolbox"), &[("token", &token)]).await;
            assert!(ben.shared().store.person_requests(&anna_id, "tasks").unwrap().is_empty());
            return;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("the page never said Ben may not propose");
}
