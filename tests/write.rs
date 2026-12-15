//! SPEC-WRITE, "The run": Ben describes a thing to do, Klopf starts Ben's AI program once,
//! checks what it printed and puts it into the draft for Anna's computer. The programs are
//! stand-ins, shell scripts in a folder of the test: no test starts a real `claude`,
//! `opencode` or `codex`.

mod common;

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::Duration,
};

use common::*;
use klopf::{
    daemon::{work, writing},
    http::text,
    proto::msg::now,
    store::GrantDirection,
    tasks::toolbox::Tool,
};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

const WORDS: &str = "Show which Docker containers run and how long they have been up.";

/// Ben and Anna, linked and verified; Anna lets Ben propose. Ben's Klopf looks for the
/// programs in `bin` only. The stand-ins note what they got in `notes`.
struct World {
    ben: TestDaemon,
    anna: TestDaemon,
    bin: tempfile::TempDir,
    notes: tempfile::TempDir,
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
    let w = World { ben, anna, bin, notes: tempfile::tempdir().unwrap() };
    // Ben's Klopf first hears from Anna's computer what Ben may do there.
    for _ in 0..75 {
        if w.draft_page().await.contains(r#"id="write""#) {
            return w;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("the draft page never came: {}", w.draft_page().await);
}

fn docker() -> Value {
    json!({ "things": [{
        "name": "docker_ps", "kind": "read",
        "label": "Show the Docker containers and how long they have run",
        "run": ["/bin/sh", "{program}"], "params": {}, "timeout": 120,
        "program": "#!/bin/sh\nexec sudo docker ps --format '{{.Names}} {{.Status}}'\n",
        "note": "Assumes docker is installed and this account may use it.",
    }] })
}

impl World {
    fn note(&self, name: &str, what: &str) -> PathBuf {
        self.notes.path().join(format!("{name}.{what}"))
    }

    /// Puts a stand-in named `name` into the folder. Each start notes its arguments (one
    /// after the other, each ended by a zero byte), its folder, what the folder holds, its
    /// standard input and its environment. Then it prints `<name>.answer` and runs `body`.
    fn stand_in(&self, name: &str, answer: &[u8], body: &str) {
        self.stand_in_with(name, "", answer, body);
    }

    /// A stand-in for opencode: asked for its version it prints `version` and nothing
    /// else; started to write, it also notes the configuration Klopf gave it.
    fn opencode(&self, version: &str, answer: &[u8]) {
        let first = format!(
            "if [ \"$*\" = \"--version\" ]; then echo asked >> '{}'; echo '{version}'; exit 0; fi",
            self.note("opencode", "versions").display()
        );
        let body = format!(
            "cat \"$OPENCODE_CONFIG_DIR/opencode.json\" > '{}'\nls -A \"$OPENCODE_CONFIG_DIR\" > '{}'",
            self.note("opencode", "config").display(),
            self.note("opencode", "config-ls").display()
        );
        self.stand_in_with("opencode", &first, answer, &body);
    }

    /// As [`World::stand_in`]; `first` runs before anything is noted.
    fn stand_in_with(&self, name: &str, first: &str, answer: &[u8], body: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(self.note(name, "answer"), answer).unwrap();
        let n = |what: &str| self.note(name, what).display().to_string();
        let script = format!(
            "#!/bin/sh\n{first}\necho start >> '{starts}'\nfor a in \"$@\"; do printf '%s\\0' \"$a\"; done > '{args}'\npwd -P > '{dir}'\nls -A > '{ls}'\nenv > '{env}'\ncat > '{stdin}'\ncat '{answer}'\n{body}\n",
            starts = n("starts"),
            args = n("args"),
            dir = n("dir"),
            ls = n("ls"),
            env = n("env"),
            stdin = n("stdin"),
            answer = n("answer"),
        );
        let path = self.bin.path().join(name);
        // Written beside and moved over, so that a start never reads half a script.
        let tmp = self.bin.path().join(format!(".{name}.tmp"));
        std::fs::write(&tmp, script).unwrap();
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(&tmp, &path).unwrap();
    }

    fn noted(&self, name: &str, what: &str) -> String {
        std::fs::read_to_string(self.note(name, what)).unwrap_or_default()
    }

    fn starts(&self, name: &str) -> usize {
        self.noted(name, "starts").lines().count()
    }

    fn arguments(&self, name: &str) -> Vec<String> {
        let all = self.noted(name, "args");
        all.strip_suffix('\0').map(|a| a.split('\0').map(str::to_owned).collect()).unwrap_or_default()
    }

    fn anna_id(&self) -> String {
        self.anna.id().to_string()
    }

    fn draft_url(&self) -> String {
        format!("/contacts/{}/work/new", self.anna_id())
    }

    /// The page with the field, the draft and what Ben may do.
    fn work_url(&self) -> String {
        format!("/contacts/{}/work", self.anna_id())
    }

    async fn form(&self, action: &str, fields: &[(&str, &str)]) -> String {
        let token = self.ben.shared().token().to_owned();
        let mut all = vec![("token", token.as_str())];
        all.extend_from_slice(fields);
        let (status, html) = post_form(&self.ben, &format!("{}/{action}", self.draft_url()), &all).await;
        assert_eq!(status, StatusCode::OK, "{action}: {html}");
        html
    }

    async fn draft_page(&self) -> String {
        let (status, html) = page(&self.ben, &self.work_url()).await;
        assert_eq!(status, StatusCode::OK);
        html
    }

    /// "Write it with …", and the page once the run ended.
    async fn write(&self, program: &str, words: &str) -> String {
        let html = self.form("write", &[("program", program), ("words", words)]).await;
        assert!(html.contains("is writing…"), "{html}");
        self.ended().await
    }

    /// The draft page once no run is in progress.
    async fn ended(&self) -> String {
        assert!(eventually(20, || writing::idle(self.ben.shared())).await, "the run did not end");
        self.draft_page().await
    }

    fn draft(&self) -> work::Draft {
        work::draft(self.ben.shared(), &self.anna_id()).unwrap()
    }

    /// The newest row of `writes`: its result and how many things it kept.
    fn last_run(&self) -> (Option<String>, u32, Option<i32>) {
        let run = self.ben.shared().store.all_writes(1).unwrap().remove(0);
        (run.result, run.things, run.exit_code)
    }

    fn run_dirs(&self) -> Vec<String> {
        std::fs::read_dir(self.ben.shared().data_dir.join("write"))
            .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default()
    }
}

/// One card of a page.
fn card<'a>(html: &'a str, id: &str) -> &'a str {
    let start = html.find(&format!(r#"id="{id}""#)).unwrap_or_else(|| panic!("no card {id}: {html}"));
    let end = html[start..].find("</section>").expect("the card's end");
    &html[start..start + end]
}

fn alive(pid: &str) -> bool {
    std::process::Command::new("/bin/kill")
        .args(["-0", pid.trim()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// The form offers the programs Klopf found and starts to write, the one chosen last
/// first. Showing it starts nothing. Without one, it has no field and says why.
#[tokio::test]
async fn the_form_offers_the_programs_klopf_found() {
    let w = world().await;

    // None found.
    let html = w.draft_page().await;
    let write = card(&html, "write");
    assert!(write.contains(text::WRITE_NONE_FOUND), "{write}");
    assert!(write.contains(r##"href="/advanced#writers-card""##), "{write}");
    assert!(!write.contains("<textarea") && !write.contains("<button"), "{write}");
    assert!(write.contains("Write it yourself"), "the form is still there: {write}");

    // Claude Code alone.
    w.stand_in("claude", b"", "");
    let html = w.draft_page().await;
    let write = card(&html, "write");
    assert!(write.contains(r#"<textarea id="write-words" name="words" rows="3" maxlength="2000""#), "{write}");
    assert!(write.contains(r#"name="program" value="claude">Write it with Claude Code</button>"#), "{write}");
    assert!(!write.contains("Codex") && !write.contains("opencode"), "{write}");
    assert!(write.contains("Klopf starts Claude Code on this computer once."), "{write}");
    assert!(write.contains("it may cost you"), "{write}");
    assert!(html.contains("What should Anna&#39;s computer do?"), "{html}");
    assert!(html.contains("data-live"), "the page follows what happens: {html}");

    // With Codex: both in sight, always in this order, the first choice standing out, and the
    // page says that Codex is offered untested.
    w.stand_in("codex", b"", "");
    let html = w.draft_page().await;
    let write = card(&html, "write");
    assert!(write.find("Write it with Claude Code") < write.find("Write it with Codex"), "{write}");
    assert!(write.find("Write it with Codex") < write.find(text::OTHER_WAYS), "not folded: {write}");
    assert!(write.contains(r#"pill--primary" name="program" value="claude""#), "{write}");
    assert!(write.contains("Klopf starts the program you choose on this computer once."), "{write}");
    assert_eq!(write.matches("pill--primary").count(), 1, "{write}");
    assert!(write.contains("Codex is offered untested: nobody has checked yet that its switches keep it"), "{write}");

    // What does not start a run: no words, too many, a program Klopf does not start, a
    // page without the token.
    let html = w.form("write", &[("program", "claude"), ("words", "  ")]).await;
    assert!(card(&html, "write").contains(text::WRITE_NEEDS_WORDS), "{html}");
    // A click before there are words chooses the program all the same, and the field waits.
    let html = w.form("write", &[("program", "codex"), ("words", "")]).await;
    let write = card(&html, "write");
    assert!(write.contains(text::WRITE_NEEDS_WORDS) && write.contains(" data-focus>"), "{write}");
    assert!(write.contains(r#"pill--primary" name="program" value="codex""#), "{write}");
    assert!(write.find("Write it with Claude Code") < write.find("Write it with Codex"), "same places: {write}");
    assert_eq!(write.matches("pill--primary").count(), 1, "{write}");
    let long = "x".repeat(2_001);
    let html = w.form("write", &[("program", "claude"), ("words", &long)]).await;
    assert!(card(&html, "write").contains(text::WRITE_TOO_LONG), "{html}");
    assert!(card(&html, "write").contains(&long), "the words stay in the field");
    for program in ["vim", ""] {
        let html = w.form("write", &[("program", program), ("words", WORDS)]).await;
        assert!(card(&html, "write").contains(text::WRITE_NO_SUCH_PROGRAM), "{program}: {html}");
    }
    let html = w.form("write", &[("program", "opencode"), ("words", WORDS)]).await;
    assert!(card(&html, "write").contains(&text::write_not_found("opencode")), "{html}");
    let (_, html) =
        post_form(&w.ben, &format!("{}/write", w.draft_url()), &[("program", "claude"), ("words", WORDS)]).await;
    assert!(!html.contains("is writing…"), "{html}");
    for name in ["claude", "codex", "opencode"] {
        assert_eq!(w.starts(name), 0, "{name} was started");
    }
    assert!(w.ben.shared().store.all_writes(10).unwrap().is_empty());

    // A run with Codex: its arguments, Klopf's rules before the words on standard input,
    // and Codex stands out from then on.
    w.stand_in("codex", docker().to_string().as_bytes(), "");
    let html = w.write("codex", WORDS).await;
    assert!(card(&html, "draft").contains("Codex wrote 1 thing. Read it before you send it."), "{html}");
    assert_eq!(
        w.arguments("codex"),
        [
            "exec",
            "--skip-git-repo-check",
            "--ephemeral",
            "--ignore-user-config",
            "--ignore-rules",
            "--sandbox",
            "read-only",
            "-c",
            "features.shell_tool=false",
            "-c",
            r#"web_search="disabled""#,
            "-c",
            r#"approval_policy="never""#,
            "--color",
            "never",
            "-"
        ]
    );
    let rules = klopf::write::rules(&BTreeSet::new());
    assert_eq!(w.noted("codex", "stdin"), format!("{rules}\nThe request:\n\n{WORDS}\n"));
    assert!(!w.noted("codex", "env").contains("CLAUDE_CODE_DISABLE_CLAUDE_MDS"));
    assert_eq!(w.draft().written_by["docker_ps"].program, "codex");
    let write = card(&html, "write");
    assert!(write.contains(r#"pill--primary" name="program" value="codex""#), "{write}");
    assert!(write.find("Write it with Claude Code") < write.find("Write it with Codex"), "same places: {write}");
    assert!(card(&html, "draft").contains("Written by Codex"), "{html}");
    assert_eq!(w.starts("claude"), 0);

    // The card under "This computer" says of Codex, and not of Claude Code, that nobody
    // has checked it.
    let (_, advanced) = page(&w.ben, "/advanced").await;
    let writers = card(&advanced, "writers-card");
    assert_eq!(writers.matches(text::WRITER_UNTESTED).count(), 1, "{writers}");
    assert!(writers.find(r#"data-program="codex""#) < writers.find(text::WRITER_UNTESTED), "{writers}");
}

/// opencode from version 2 is started with one message, nothing on standard input, and a
/// configuration of Klopf's own in a folder that is gone afterwards. Before each run Klopf
/// asks its version: an older one would run with all its tools and is never started.
#[tokio::test]
async fn opencode_gets_klopfs_own_configuration_and_version_1_is_never_started() {
    let w = world().await;
    let ben = w.ben.shared();
    w.opencode("2.4.5", docker().to_string().as_bytes());

    // Offered, without the line for a program nobody has checked. With Codex beside it, the
    // line names Codex alone.
    let html = w.draft_page().await;
    let write = card(&html, "write");
    assert!(write.contains(r#"name="program" value="opencode">Write it with opencode</button>"#), "{write}");
    assert!(!write.contains("offered untested"), "{write}");
    w.stand_in("codex", b"", "");
    let html = w.draft_page().await;
    let write = card(&html, "write");
    assert!(write.contains("Codex is offered untested") && !write.contains("opencode and Codex"), "{html}");
    std::fs::remove_file(w.bin.path().join("codex")).unwrap();
    assert_eq!(w.noted("opencode", "versions"), "", "showing the form starts nothing");

    let html = w.write("opencode", WORDS).await;
    assert!(card(&html, "draft").contains("opencode wrote 1 thing. Read it before you send it."), "{html}");
    assert!(card(&html, "draft").contains("Written by opencode</p>"), "{html}");
    assert_eq!(w.draft().written_by["docker_ps"].program, "opencode");
    assert_eq!(w.last_run(), (Some("ok".into()), 1, Some(0)));

    // How it was started.
    let rules = klopf::write::rules(&BTreeSet::new());
    assert_eq!(
        w.arguments("opencode"),
        ["run", "--standalone", "--agent", "klopf-write", "--archived", &format!("{rules}\nThe request:\n\n{WORDS}\n")]
    );
    assert_eq!(w.noted("opencode", "stdin"), "", "nothing on standard input");
    assert_eq!(w.noted("opencode", "ls"), "", "an empty folder");
    assert_eq!(w.noted("opencode", "versions").lines().count(), 1, "asked for its version before the run");
    let env = w.noted("opencode", "env");
    let config_dir = env.lines().find_map(|l| l.strip_prefix("OPENCODE_CONFIG_DIR=")).expect("the folder's name");
    assert!(Path::new(config_dir).starts_with(ben.data_dir.join("write")), "{config_dir}");
    assert_ne!(config_dir.trim_end(), w.noted("opencode", "dir").trim_end(), "not the folder it runs in");
    assert!(env.contains("OPENCODE_DISABLE_PROJECT_CONFIG=1\n"), "{env}");
    assert!(env.contains("OPENCODE_DISABLE_CLAUDE_CODE=1\n"), "{env}");
    assert_eq!(w.noted("opencode", "config-ls"), "opencode.json\n");
    let config: Value = serde_json::from_str(&w.noted("opencode", "config")).unwrap();
    assert_eq!(config["agents"]["klopf-write"]["steps"], 1, "{config}");
    assert_eq!(
        config["agents"]["klopf-write"]["permissions"],
        json!([{ "action": "*", "resource": "*", "effect": "deny" }])
    );
    let denied: Vec<&str> =
        config["policies"].as_array().unwrap().iter().map(|p| p["action"].as_str().unwrap()).collect();
    assert_eq!(denied, ["tool.use", "mcp.use", "skill.use", "plugin.use"]);
    assert!(config["policies"].as_array().unwrap().iter().all(|p| p["effect"] == "deny" && p["resource"] == "*"));
    assert!(!Path::new(config_dir).exists() && w.run_dirs().iter().all(|d| d == "last.log"), "{:?}", w.run_dirs());

    // Version 1, and one that does not say its version: asked, and not started to write.
    for (version, why) in [
        ("1.14.3", "Klopf did not start opencode: Version 1.14.3. Klopf needs opencode 2 or newer. Nothing was kept."),
        (
            "no idea",
            "Klopf did not start opencode: It did not say its version, so Klopf does not use it. Nothing was kept.",
        ),
    ] {
        let starts = w.starts("opencode");
        w.opencode(version, docker().to_string().as_bytes());
        let html = w.write("opencode", "Show the uptime.").await;
        let write = card(&html, "write");
        assert!(write.contains(why), "{version}: {write}");
        assert!(write.contains("Show the uptime.</textarea>"), "the words stay: {write}");
        assert_eq!(w.starts("opencode"), starts, "{version}: started to write");
        assert_eq!(w.last_run(), (Some("not_started".into()), 0, None));
        assert_eq!(w.draft().tools.len(), 1, "nothing was added");
        assert!(w.run_dirs().iter().all(|d| d == "last.log"), "{:?}", w.run_dirs());
    }

    // Once Klopf has asked it under "This computer", the form no longer offers it.
    let token = ben.token().to_owned();
    let (status, advanced) = post_form(&w.ben, "/advanced/programs/check", &[("token", token.as_str())]).await;
    assert_eq!(status, StatusCode::OK, "{advanced}");
    assert!(card(&advanced, "writers-card").contains(text::WRITER_NO_VERSION), "{advanced}");
    let html = w.draft_page().await;
    assert!(!card(&html, "write").contains("<button"), "{html}");
    assert!(card(&html, "write").contains(text::WRITE_NONE_FOUND), "{html}");
}

/// A run puts a marked thing into the draft: started without a shell with exactly Klopf's
/// arguments, in an empty folder of its own that is gone afterwards, the words on
/// standard input. Activity names the run and not the words.
#[tokio::test]
async fn a_run_puts_a_marked_thing_into_the_draft() {
    use std::os::unix::fs::PermissionsExt;

    let w = world().await;
    let ben = w.ben.shared();
    // A thing already in the draft: its short name is taken.
    let uptime: Tool = serde_json::from_value(json!({
        "name": "uptime", "kind": "read", "label": "Show the uptime", "run": ["/usr/bin/uptime"] }))
    .unwrap();
    work::save_draft(ben, &w.anna_id(), &work::Draft { tools: vec![uptime], ..Default::default() }).unwrap();
    // Words and a fence around the answer are left out; what it prints as errors is kept.
    let answer = format!("Here it is:\n```json\n{}\n```\n", docker());
    w.stand_in("claude", answer.as_bytes(), "echo 'a warning' >&2");

    // The page that started it: it says so, offers "Stop", and reloads by itself.
    let html = w.form("write", &[("program", "claude"), ("words", WORDS)]).await;
    let write = card(&html, "write");
    assert!(write.contains("Claude Code is writing…"), "{write}");
    assert!(write.contains(&format!(r#"action="{}/stop""#, w.draft_url())), "{write}");
    assert!(!write.contains("<textarea"), "{write}");
    assert!(html.contains("data-live"), "{html}");

    let html = w.ended().await;
    assert!(card(&html, "draft").contains("Claude Code wrote 1 thing. Read it before you send it."), "{html}");
    assert!(card(&html, "write").contains("Write it with Claude Code"), "{html}");

    // How it was started.
    let rules = klopf::write::rules(&["uptime".to_owned()].into());
    assert!(rules.contains("Short names that are taken: uptime\n"));
    assert_eq!(
        w.arguments("claude"),
        [
            "-p",
            "--safe-mode",
            "--tools",
            "",
            "--disallowedTools",
            "mcp__*",
            "--strict-mcp-config",
            "--permission-mode",
            "dontAsk",
            "--settings",
            r#"{"disableAllHooks": true}"#,
            "--system-prompt",
            rules.as_str(),
            "--no-session-persistence",
            "--output-format",
            "text"
        ]
    );
    assert_eq!(w.noted("claude", "stdin"), format!("The request:\n\n{WORDS}\n"));
    assert!(w.noted("claude", "env").lines().any(|l| l == "CLAUDE_CODE_DISABLE_CLAUDE_MDS=1"));
    let write_dir = ben.data_dir.join("write");
    let run_dir = PathBuf::from(w.noted("claude", "dir").trim());
    assert_eq!(run_dir.parent(), Some(write_dir.canonicalize().unwrap().as_path()));
    assert!(run_dir.file_name().unwrap().to_string_lossy().starts_with("run-"));
    assert_eq!(w.noted("claude", "ls"), "", "the folder was empty");
    assert!(!run_dir.exists(), "the folder is gone after the run");
    assert_eq!(std::fs::metadata(&write_dir).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(w.starts("claude"), 1);
    // What it printed as errors: the newest run only, for this account alone.
    let log = write_dir.join("last.log");
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "a warning\n");
    assert_eq!(std::fs::metadata(&log).unwrap().permissions().mode() & 0o777, 0o600);

    // The draft: the thing, its text and its mark. Nothing is shared or sent.
    let d = w.draft();
    assert_eq!(d.tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["uptime", "docker_ps"]);
    let t = &d.tools[1];
    assert_eq!(
        (t.source.as_deref(), t.sha256.as_deref(), t.timeout),
        (Some("written-here/docker_ps"), None, Some(120))
    );
    assert_eq!(d.texts["docker_ps"], "#!/bin/sh\nexec sudo docker ps --format '{{.Names}} {{.Status}}'\n");
    let mark = &d.written_by["docker_ps"];
    assert_eq!((mark.program.as_str(), mark.words.as_str(), mark.changed), ("claude", WORDS, false));
    assert_eq!(mark.note, "Assumes docker is installed and this account may use it.");
    assert!(!ben.data_dir.join("written").exists(), "nothing leaves the draft before it is sent");
    assert_eq!(w.last_run(), (Some("ok".into()), 1, Some(0)));

    // The row of the draft.
    let draft = card(&html, "draft");
    for expected in [
        r#"data-written-by="claude""#,
        "Written by Claude Code</p>",
        "From your words: “Show which Docker containers run and how long they have been up.”",
        "🔍 It only looks.",
        "It assumed: Assumes docker is installed and this account may use it.",
        "Its program uses: sudo",
        r#"<details class="program" id="program-docker_ps" open>"#,
        "Show the program (2 lines)",
        "exec sudo docker ps",
    ] {
        assert!(draft.contains(expected), "the draft lacks {expected}: {draft}");
    }

    // Activity: when, which program, for whom and how it ended. Never the words.
    let (_, activity) = page(&w.ben, "/activity").await;
    assert!(activity.contains("Claude Code wrote for Anna&#39;s computer."), "{activity}");
    assert!(activity.contains("Wrote 1 thing in "), "{activity}");
    assert!(!activity.contains("Docker"), "{activity}");
    let (_, of_agent) = page(&w.ben, "/activity?agent=tax").await;
    assert!(!of_agent.contains("Claude Code wrote"), "the run belongs to no agent");

    // "Change" keeps what the form has no field for. Saved as it was, the mark stays.
    let (_, html) = page(&w.ben, &format!("{}?edit=docker_ps", w.draft_url())).await;
    assert!(html.contains(r#"<input type="hidden" name="timeout" value="120">"#), "{html}");
    let mut thing = vec![
        ("label", "Show the Docker containers and how long they have run"),
        ("kind", "read"),
        ("name", "docker_ps"),
        ("run", "/bin/sh\n{program}"),
        ("folder", "written-here"),
        ("text", "#!/bin/sh\nexec sudo docker ps --format '{{.Names}} {{.Status}}'\n"),
        ("edit", "docker_ps"),
        ("timeout", "120"),
    ];
    let html = w.form("thing", &thing).await;
    assert!(card(&html, "draft").contains("Written by Claude Code</p>"), "{html}");
    assert!(!html.contains("wrote 1 thing"), "the sentence goes with the next step");
    // Saved with a change, it says so.
    thing[0] = ("label", "Show the Docker containers");
    let html = w.form("thing", &thing).await;
    assert!(card(&html, "draft").contains("Written by Claude Code, changed by you</p>"), "{html}");
    let d = w.draft();
    assert!(d.written_by["docker_ps"].changed);
    assert_eq!(d.tools.iter().find(|t| t.name == "docker_ps").unwrap().timeout, Some(120));

    // A second run cannot take the name of the first.
    let html = w.write("claude", WORDS).await;
    assert!(card(&html, "write").contains("It named a thing docker_ps, and that short name is taken."), "{html}");
    assert!(w.noted("claude", "args").contains("Short names that are taken: docker_ps, uptime\n"));
    assert_eq!(w.draft(), d, "nothing was kept");

    // Sent: the program is in Klopf's folder, and the draft and its marks are empty.
    let html = w.form("send", &[]).await;
    assert!(html.contains("Sent to Anna."), "{html}");
    assert!(w.draft().is_empty() && w.draft().written_by.is_empty());
    let file = ben.data_dir.join("written").join(w.anna_id()).join("docker_ps");
    assert!(std::fs::read_to_string(file).unwrap().contains("exec sudo docker ps"));

    // Taken out, the mark goes with the thing.
    w.stand_in("claude", json!({ "things": [docker()["things"][0].clone()] }).to_string().as_bytes(), "");
    work::save_draft(ben, &w.anna_id(), &work::Draft::default()).unwrap();
    let mut other = docker();
    other["things"][0]["name"] = "docker_two".into();
    w.stand_in("claude", other.to_string().as_bytes(), "");
    w.write("claude", WORDS).await;
    assert!(w.draft().written_by.contains_key("docker_two"));
    w.form("remove", &[("part", "tool:docker_two")]).await;
    assert!(w.draft().written_by.is_empty() && w.draft().texts.is_empty() && w.draft().tools.is_empty());
}

/// An answer that does not pass a check keeps nothing: the page says in one sentence which
/// program failed and why, keeps the words in the field and offers "Try again".
#[tokio::test]
async fn an_answer_that_does_not_fit_keeps_nothing() {
    let w = world().await;
    let with = |change: &dyn Fn(&mut Value)| {
        let mut v = docker();
        change(&mut v);
        v.to_string().into_bytes()
    };
    let five = with(&|v| {
        let one = v["things"][0].clone();
        v["things"] = (0..5)
            .map(|i| {
                let mut t = one.clone();
                t["name"] = format!("docker_{i}").into();
                t
            })
            .collect::<Vec<_>>()
            .into();
    });
    let twice = with(&|v| {
        let one = v["things"][0].clone();
        v["things"] = vec![one.clone(), one].into();
    });
    // (what it prints, what else it does, the result, the sentence)
    let cases: Vec<(Vec<u8>, &str, &str, &str)> = vec![
        (b"I cannot help with that.".to_vec(), "", "bad_answer", "is not the JSON that Klopf asked for"),
        (with(&|v| v["things"][0]["env"] = "X=1".into()), "", "bad_answer", "a field Klopf does not know: env"),
        (five, "", "bad_answer", "It wrote 5 things. Klopf takes at most 4 at a time."),
        (twice, "", "bad_answer", "docker_ps, and that short name is taken"),
        (vec![b'{', 0xff, 0xfe, b'}'], "", "bad_answer", "Its answer is not text."),
        (
            with(&|v| v["things"][0]["program"] = Value::Null),
            "",
            "bad_answer",
            "docker_ps runs {program} but brings no program text",
        ),
        (with(&|v| v["things"][0]["run"] = vec!["docker", "ps"].into()), "", "bad_answer", "did not fit"),
        (vec![], "head -c 300000 /dev/zero | tr '\\0' 'x'", "bad_answer", "longer than 262,144 bytes"),
        // A good answer does not count when the program failed.
        (
            docker().to_string().into_bytes(),
            "echo 'first' >&2; echo 'quota <b>used</b> up' >&2; exit 3",
            "failed",
            "Claude Code failed with exit code 3: quota &lt;b&gt;used&lt;/b&gt; up",
        ),
        // Without a line as an error, the first line it printed.
        (
            "Not logged in · Please run /login\n".as_bytes().to_vec(),
            "exit 1",
            "failed",
            "Claude Code failed with exit code 1: Not logged in · Please run /login",
        ),
        (vec![], "exit 2", "failed", "Claude Code failed with exit code 2. Nothing was kept."),
    ];
    for (i, (answer, body, result, sentence)) in cases.iter().enumerate() {
        w.stand_in("claude", answer, body);
        let html = w.write("claude", WORDS).await;
        let write = card(&html, "write");
        assert!(write.contains(sentence), "case {i}: {write}");
        assert!(write.contains(r#"class="feedback bad""#), "case {i}: {write}");
        assert!(write.contains(&format!(">{WORDS}</textarea>")), "case {i}: the words stay: {write}");
        assert!(write.contains("Try again with Claude Code</button>"), "case {i}: {write}");
        assert!(w.draft().is_empty(), "case {i}: something was kept");
        let (kept, things, _) = w.last_run();
        assert_eq!((kept.as_deref(), things), (Some(*result), 0), "case {i}");
        assert_eq!(w.starts("claude"), i + 1, "Klopf never tries again by itself");
        assert_eq!(w.run_dirs(), ["last.log"], "case {i}: the run's folder is gone");
    }
    assert!(!w.ben.shared().data_dir.join("written").exists());

    // The time limit: it is ended with what it started.
    let pid = w.note("claude", "pid");
    w.ben.shared().writing.set_limit(Duration::from_secs(1));
    w.stand_in("claude", b"", &format!("sleep 300 &\necho $! > '{}'\nwait", pid.display()));
    let html = w.write("claude", WORDS).await;
    assert!(
        card(&html, "write").contains("Claude Code did not end within 1 seconds, so Klopf ended it. Nothing was kept."),
        "{html}"
    );
    assert_eq!(w.last_run(), (Some("timeout".into()), 0, None));
    let child = std::fs::read_to_string(&pid).unwrap();
    assert!(eventually(5, || !alive(&child)).await, "what it started still runs");
    assert!(w.draft().is_empty());

    // A program that is gone since the page was shown.
    std::fs::remove_file(w.bin.path().join("claude")).unwrap();
    let html = w.form("write", &[("program", "claude"), ("words", WORDS)]).await;
    assert!(card(&html, "write").contains("Klopf does not find Claude Code on this computer any more."), "{html}");
    assert_eq!(w.ben.shared().store.all_writes(100).unwrap().len(), cases.len() + 1);

    // Activity lists each run with how it ended, and none of what was printed.
    let (_, activity) = page(&w.ben, "/activity").await;
    for expected in ["Its answer did not fit", "Failed with exit code 3", "at the time limit"] {
        assert!(activity.contains(expected), "Activity lacks {expected}: {activity}");
    }
    assert!(!activity.contains("quota") && !activity.contains("Docker"), "{activity}");
}

/// "Stop" ends the program and what it started; nothing is kept. While one writes, a
/// second start is refused. A daemon that stops ends the run too.
#[tokio::test]
async fn stop_ends_the_program_and_what_it_started() {
    let w = world().await;
    let pid = w.note("claude", "pid");
    let body = format!("sleep 300 &\necho \"$! $$\" > '{}'\nwait", pid.display());
    w.stand_in("claude", docker().to_string().as_bytes(), &body);

    let html = w.form("write", &[("program", "claude"), ("words", WORDS)]).await;
    assert!(card(&html, "write").contains("Claude Code is writing…"), "{html}");
    assert!(eventually(10, || pid.exists() && !w.noted("claude", "pid").trim().is_empty()).await);
    let pids: Vec<String> = w.noted("claude", "pid").split_whitespace().map(str::to_owned).collect();
    assert!(pids.iter().all(|p| alive(p)), "{pids:?}");
    assert_eq!(w.last_run(), (None, 0, None), "the run is open");
    let (_, activity) = page(&w.ben, "/activity").await;
    assert!(activity.contains("It is writing now."), "{activity}");

    // One run at a time on this computer.
    let html = w.form("write", &[("program", "claude"), ("words", "Another thing.")]).await;
    assert!(card(&html, "write").contains("Claude Code is still writing for Anna&#39;s computer."), "{html}");
    assert_eq!(w.starts("claude"), 1);

    // "Stop".
    w.form("stop", &[]).await;
    let html = w.ended().await;
    let write = card(&html, "write");
    assert!(write.contains("You stopped Claude Code. Nothing was kept."), "{write}");
    assert!(write.contains(&format!(">{WORDS}</textarea>")), "{write}");
    assert!(eventually(5, || pids.iter().all(|p| !alive(p))).await, "{pids:?} still run");
    assert!(w.draft().is_empty());
    assert_eq!(w.last_run(), (Some("stopped".into()), 0, None));
    assert_eq!(w.run_dirs(), ["last.log"]);
    // "Stop" without a run changes nothing.
    w.form("stop", &[]).await;
    assert_eq!(w.ben.shared().store.all_writes(10).unwrap().len(), 1);

    // The daemon stops while a program writes: the program ends, and the row that stayed
    // open reads "stopped" at the next start.
    std::fs::remove_file(&pid).unwrap();
    w.form("write", &[("program", "claude"), ("words", WORDS)]).await;
    assert!(eventually(10, || pid.exists() && !w.noted("claude", "pid").trim().is_empty()).await);
    let pids: Vec<String> = w.noted("claude", "pid").split_whitespace().map(str::to_owned).collect();
    let World { ben, anna, bin: _bin, notes: _notes } = w;
    let lookup = iroh::address_lookup::memory::MemoryLookup::new();
    let dir = stop(ben).await;
    assert!(eventually(5, || pids.iter().all(|p| !alive(p))).await, "{pids:?} still run");
    let ben = start_again(dir, &lookup).await;
    let runs = ben.shared().store.all_writes(10).unwrap();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].result.as_deref(), Some("stopped"));
    let (_, activity) = page(&ben, "/activity").await;
    assert!(activity.contains("Stopped when Klopf stopped."), "{activity}");
    assert!(!activity.contains("It is writing now."), "{activity}");
    assert!(work::draft(ben.shared(), &anna.id().to_string()).unwrap().is_empty());
    assert!(writing::idle(ben.shared()));
}

/// The acceptance test of SPEC-WRITE, steps 1 to 4, on both computers: Ben's AI program
/// writes a thing, Ben sends it, Anna's Klopf fetches the program and her approval shows
/// its text and the hint words, Anna approves, and Ben's call runs it on Anna's computer.
#[tokio::test]
async fn what_the_ai_wrote_goes_to_anna_who_approves_and_ben_runs_it() {
    let w = world().await;
    let ben = w.ben.shared();
    let (anna_id, ben_id) = (w.anna_id(), w.ben.id().to_string());
    let work_url = format!("/contacts/{anna_id}/work");
    let program = "#!/bin/sh\n# needs neither curl nor sudo\necho 'containers: none'\n";
    let answer = json!({ "things": [{
        "name": "docker_ps", "kind": "read", "label": "Show which Docker containers run",
        "run": ["/bin/sh", "{program}"], "params": {}, "program": program,
        "note": "Assumes nothing about the other computer.",
    }] });
    w.stand_in("claude", answer.to_string().as_bytes(), "");

    // 1 and 2: Claude Code is offered, and a run puts the marked thing into the draft.
    let html = w.draft_page().await;
    assert!(card(&html, "write").contains("Write it with Claude Code"), "{html}");
    let html = w.write("claude", WORDS).await;
    assert!(card(&html, "draft").contains("Written by Claude Code</p>"), "{html}");
    assert!(card(&html, "draft").contains("Its program uses: sudo, curl"), "{html}");

    // 3: a task with it, and "Send to Anna". The program lies in Klopf's folder, which is
    // shared with Anna's computer for tasks alone.
    let task = [("name", "docker"), ("purpose", "Look at Docker."), ("days", "1"), ("op-docker_ps", "1")];
    let html = w.form("task", &task).await;
    assert!(html.contains("A new task: docker, for 1 day"), "{html}");
    let html = w.form("send", &[]).await;
    assert!(html.contains("Sent to Anna."), "{html}");
    let folder = ben.data_dir.join("written").join(&anna_id);
    assert_eq!(std::fs::read_to_string(folder.join("docker_ps")).unwrap(), program);
    let given = ben.store.grants(GrantDirection::Given, Some(&anna_id)).unwrap();
    assert_eq!(given.len(), 1, "{given:?}");
    assert_eq!(
        (given[0].own_agent.as_str(), given[0].peer_agent.as_str(), given[0].label.as_str()),
        ("_person", "tasks", "written-here")
    );

    // Anna's Klopf fetched the program: her approval names it with its hint words, and her
    // conversation with Ben shows its text.
    let mut proposal = Value::Null;
    for _ in 0..75 {
        let (_, list) = api(&w.anna, Method::GET, "/approvals", None).await;
        if let Some(p) = list.as_array().unwrap().iter().find(|a| a["kind"] == "proposal") {
            proposal = p.clone();
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_ne!(proposal, Value::Null, "no proposal waits for Anna");
    let shown = proposal.to_string();
    assert!(shown.contains("written-here/docker_ps"), "{shown}");
    assert!(shown.contains("new program, 3 lines"), "{shown}");
    assert!(shown.contains(r#""uses":["sudo","curl"]"#), "{shown}");
    assert!(
        !shown.contains("Claude Code") && !shown.contains(WORDS),
        "the mark and Ben's words stay with Ben: {shown}"
    );
    // "Tell me more" in her conversation with Ben leads to the step with the program.
    let mut read = false;
    for step in 1..=4 {
        let url = format!("/contacts/{ben_id}?approval={}&step={step}", proposal["seq"]);
        let (_, conversation) = page(&w.anna, &url).await;
        if conversation.contains("echo &#39;containers: none&#39;") {
            assert!(conversation.contains("new program, 3 lines"), "{conversation}");
            read = true;
        }
    }
    assert!(read, "no step of the approval shows Anna the program's text");

    // 4: Anna approves, and Ben's call runs the program on Anna's computer.
    let allow = format!("/approvals/{}/allow", proposal["seq"]);
    let (status, body) = api(&w.anna, Method::POST, &allow, Some(json!({ "changes": "now" }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let says = |what: &'static str| {
        let (d, url) = (&w.ben, work_url.clone());
        async move {
            for _ in 0..75 {
                let (_, html) = page(d, &url).await;
                if html.contains(what) {
                    return html;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            panic!("{url} never said {what}: {}", page(d, &url).await.1);
        }
    };
    says("Until ").await;
    let agent = work::tasks(ben, &anna_id).unwrap()[0].agent.clone().unwrap();
    let token = ben.token().to_owned();
    let fields = [("token", token.as_str()), ("agent", agent.as_str()), ("op", "docker_ps")];
    let (status, html) = post_form(&w.ben, &format!("{work_url}/do"), &fields).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    says("containers: none").await;
}
