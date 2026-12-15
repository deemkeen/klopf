//! SPEC-WRITE, "The programs Klopf knows": the card "Programs that can write for you"
//! under "This computer". The programs are stand-ins, shell scripts in a folder of the
//! test: no test starts a real `claude`, `opencode` or `codex`.

mod common;

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use common::*;
use iroh::address_lookup::memory::MemoryLookup;
use klopf::http::text;
use reqwest::StatusCode;

/// A daemon that looks for the programs in `bin` only, and the folder the stand-ins write
/// their notes to.
struct World {
    d: TestDaemon,
    bin: tempfile::TempDir,
    notes: tempfile::TempDir,
}

async fn world(limit: Duration) -> World {
    let d = start(&MemoryLookup::new()).await;
    set_up(&d, "Ben", "Office Mac");
    let bin = tempfile::tempdir().unwrap();
    d.shared().writers.look_in(bin.path(), limit);
    World { d, bin, notes: tempfile::tempdir().unwrap() }
}

impl World {
    /// Puts a stand-in named `name` into the folder. It notes each start in
    /// `<name>.starts`: its arguments, its folder, what the folder holds and how many
    /// bytes wait on standard input. Then it runs `body`.
    fn stand_in(&self, name: &str, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        let notes = self.notes.path().join(format!("{name}.starts"));
        let script = format!(
            "#!/bin/sh\nprintf '%s|%s|%s|%s\\n' \"$*\" \"$(pwd -P)\" \"$(ls -A | tr '\\n' ' ')\" \"$(wc -c | tr -d ' ')\" >> '{}'\n{body}\n",
            notes.display()
        );
        let path = self.bin.path().join(name);
        // Written beside and moved over, so that a start never reads half a script.
        let tmp = self.bin.path().join(format!(".{name}.tmp"));
        std::fs::write(&tmp, script).unwrap();
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(&tmp, &path).unwrap();
    }

    /// The starts of a stand-in: (arguments, folder, what it holds, bytes on standard input).
    fn starts(&self, name: &str) -> Vec<(String, String, String, String)> {
        std::fs::read_to_string(self.notes.path().join(format!("{name}.starts")))
            .unwrap_or_default()
            .lines()
            .map(|l| {
                let mut parts = l.split('|').map(str::to_owned);
                let mut next = || parts.next().unwrap_or_default();
                (next(), next(), next(), next())
            })
            .collect()
    }

    fn arguments(&self, name: &str) -> Vec<String> {
        self.starts(name).into_iter().map(|s| s.0).collect()
    }

    async fn card(&self) -> String {
        let (status, html) = page(&self.d, "/advanced").await;
        assert_eq!(status, StatusCode::OK);
        card_of(&html)
    }

    /// "Check again", and the card of the answered page.
    async fn check(&self) -> String {
        let token = self.d.shared().token().to_owned();
        let (status, html) = post_form(&self.d, "/advanced/programs/check", &[("token", &token)]).await;
        assert_eq!(status, StatusCode::OK, "{html}");
        card_of(&html)
    }

    fn ask_dir(&self) -> PathBuf {
        self.d.shared().data_dir.join("write").join("ask")
    }
}

fn card_of(html: &str) -> String {
    let start = html.find(r#"id="writers-card""#).expect("the card");
    let end = html[start..].find("</section>").expect("the card's end");
    html[start..start + end].to_owned()
}

/// The row of one program in the card.
fn row<'a>(card: &'a str, command: &str) -> &'a str {
    let start = card.find(&format!(r#"data-program="{command}""#)).unwrap_or_else(|| panic!("no row for {command}"));
    let end = card[start..].find("</li>").expect("the row's end");
    &card[start..start + end]
}

fn alive(pid: &str) -> bool {
    std::process::Command::new("/bin/kill")
        .args(["-0", pid.trim()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn same_dir(a: &str, b: &Path) -> bool {
    Path::new(a) == b.canonicalize().unwrap_or_else(|_| b.to_path_buf())
}

/// The card lists the three programs. A found one is asked once when the page is opened,
/// in an empty folder of Klopf's own and with empty standard input; "Check again" asks
/// again, and only with the page's token.
#[tokio::test]
async fn the_card_says_what_is_found_and_what_it_says() {
    let w = world(Duration::from_secs(10)).await;
    w.stand_in("claude", r#"[ "$*" = "auth status" ] && exit 0; exit 2"#);
    w.stand_in(
        "opencode",
        r#"case "$*" in
  --version) echo 2.4.5 ;;
  "auth list --format json") echo '[{"provider":"anthropic"}]' ;;
  *) exit 2 ;;
esac"#,
    );

    // The first page: found, and Klopf is asking, or it already heard.
    let card = w.card().await;
    assert!(card.contains(text::WRITERS_TITLE) && card.contains(text::WRITERS_HOW), "{card}");
    assert!(card.contains("<code>klopf service install</code>"), "{card}");
    assert!(row(&card, "claude").contains("Claude Code") && row(&card, "claude").contains(text::WRITER_FOUND));
    assert!(row(&card, "codex").contains(text::WRITER_NOT_FOUND) && !row(&card, "codex").contains("<code>"), "{card}");
    let claude = w.bin.path().join("claude").display().to_string();
    assert!(card.contains(&format!("Claude Code: <code>{claude}</code>")), "the path it was found at: {card}");

    assert!(eventually(10, || w.arguments("opencode").len() == 2 && w.arguments("claude").len() == 1).await);
    let mut card = w.card().await;
    for _ in 0..50 {
        if !card.contains(text::WRITER_ASKING) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        card = w.card().await;
    }
    assert!(row(&card, "claude").contains(text::WRITER_LOGGED_IN), "{card}");
    assert!(row(&card, "opencode").contains(text::WRITER_LOGGED_IN), "{card}");
    assert!(!card.contains(text::WRITER_ASKING) && !card.contains(text::WRITERS_CHECKED), "{card}");

    // How each was started.
    assert_eq!(w.arguments("claude"), ["auth status"]);
    assert_eq!(w.arguments("opencode"), ["--version", "auth list --format json"]);
    assert!(w.starts("codex").is_empty());
    let ask_dir = w.ask_dir();
    assert!(!ask_dir.exists(), "the folder is gone after the round");
    for (_, dir, holds, stdin) in w.starts("claude").into_iter().chain(w.starts("opencode")) {
        assert!(
            same_dir(Path::new(&dir).parent().unwrap().to_str().unwrap(), ask_dir.parent().unwrap()),
            "started in {dir}"
        );
        assert!(dir.ends_with("/write/ask"), "started in {dir}");
        assert_eq!(holds, "", "the folder is empty");
        assert_eq!(stdin, "0", "standard input is empty");
    }

    // Opening the page again within ten minutes asks nobody.
    for _ in 0..3 {
        w.card().await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(w.arguments("claude").len(), 1, "not asked again");

    // A form without the page's token asks nobody.
    let (status, html) = post_form(&w.d, "/advanced/programs/check", &[("token", "wrong")]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(html.contains(text::STALE_PAGE));
    assert_eq!(w.arguments("claude").len(), 1);

    // "Check again" asks now, and the answer is the page.
    w.stand_in("claude", "exit 1");
    let card = w.check().await;
    assert_eq!(w.arguments("claude").len(), 2);
    assert!(card.contains(text::WRITERS_CHECKED), "{card}");
    assert!(row(&card, "claude").contains(text::WRITER_NOT_LOGGED_IN), "{card}");
    assert!(row(&card, "opencode").contains(text::WRITER_LOGGED_IN), "{card}");

    // Another exit code is no answer.
    w.stand_in("claude", "exit 3");
    assert!(row(&w.check().await, "claude").contains(text::WRITER_NO_ANSWER));

    // A program installed since is asked when the page is opened, without the button.
    w.stand_in("codex", r#"[ "$*" = "login status" ] && exit 0; exit 2"#);
    assert!(row(&w.card().await, "codex").contains(text::WRITER_FOUND));
    assert!(eventually(10, || w.arguments("codex").len() == 1).await, "the new program is asked");
    let mut codex_row = String::new();
    for _ in 0..50 {
        codex_row = row(&w.card().await, "codex").to_owned();
        if codex_row.contains(text::WRITER_LOGGED_IN) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(codex_row.contains(text::WRITER_LOGGED_IN), "{codex_row}");
    assert_eq!(w.arguments("codex"), ["login status"]);

    // Taken away again: not found, and nothing of what it said stays.
    std::fs::remove_file(w.bin.path().join("claude")).unwrap();
    let card = w.card().await;
    assert!(row(&card, "claude").contains(text::WRITER_NOT_FOUND), "{card}");
    assert!(!row(&card, "claude").contains(text::WRITER_NO_ANSWER), "{card}");
}

/// opencode before version 2 is found and named as too old; Klopf does not ask it
/// anything else. One that prints no version is not used either.
#[tokio::test]
async fn opencode_before_version_2_is_too_old() {
    let w = world(Duration::from_secs(10)).await;
    w.stand_in("opencode", r#"[ "$*" = "--version" ] && { echo 1.14.3; exit 0; }; echo '[1]'"#);
    let card = w.check().await;
    let opencode = row(&card, "opencode");
    assert!(opencode.contains(text::WRITER_TOO_OLD), "{card}");
    assert!(opencode.contains("Version 1.14.3. Klopf needs opencode 2 or newer."), "{card}");
    assert!(!opencode.contains(text::WRITER_LOGGED_IN), "{card}");
    assert_eq!(w.arguments("opencode"), ["--version"], "an old one is not asked for its logins");

    w.stand_in("opencode", r#"[ "$*" = "--version" ] && { echo "<b>no idea</b>"; exit 0; }; echo '[1]'"#);
    let card = w.check().await;
    let opencode = row(&card, "opencode");
    assert!(opencode.contains(text::WRITER_NOT_USED) && opencode.contains(text::WRITER_NO_VERSION), "{card}");
    assert!(!card.contains("no idea"), "what it printed is not shown: {card}");

    // Version 2 and newer: logged in when its list has an entry.
    for (version, list, sentence) in [
        ("2.0.0", "[]", text::WRITER_NOT_LOGGED_IN),
        ("v3.1.0", r#"[{"provider":"anthropic"}]"#, text::WRITER_LOGGED_IN),
        ("opencode 2.4.5", "no logins yet", text::WRITER_NO_ANSWER),
    ] {
        w.stand_in("opencode", &format!(r#"[ "$*" = "--version" ] && {{ echo '{version}'; exit 0; }}; echo '{list}'"#));
        let card = w.check().await;
        assert!(row(&card, "opencode").contains(sentence), "{version} {list}: {card}");
        assert!(row(&card, "opencode").contains(text::WRITER_FOUND), "{card}");
    }
}

/// A program that does not answer in time is ended, with what it started, and the card
/// says that it did not answer.
#[tokio::test]
async fn a_program_that_hangs_is_ended() {
    let w = world(Duration::from_millis(500)).await;
    let pid = w.notes.path().join("pid");
    let child = w.notes.path().join("child");
    w.stand_in("claude", &format!("echo $$ > '{}'\nsleep 60 &\necho $! > '{}'\nwait", pid.display(), child.display()));
    let started = std::time::Instant::now();
    let card = w.check().await;
    assert!(started.elapsed() < Duration::from_secs(8), "the limit holds: {:?}", started.elapsed());
    assert!(row(&card, "claude").contains(text::WRITER_NO_ANSWER), "{card}");
    let (pid, child) = (std::fs::read_to_string(&pid).unwrap(), std::fs::read_to_string(&child).unwrap());
    assert!(eventually(5, || !alive(&pid) && !alive(&child)).await, "the program and what it started are ended");
    assert!(!w.ask_dir().exists());

    // A program that prints without end is cut off and ended too.
    w.stand_in("codex", "yes");
    std::fs::remove_file(w.bin.path().join("claude")).unwrap();
    let started = std::time::Instant::now();
    let card = w.check().await;
    assert!(started.elapsed() < Duration::from_secs(8), "{:?}", started.elapsed());
    assert!(row(&card, "codex").contains(text::WRITER_FOUND), "{card}");
}

/// With none of the three on the computer the card says so for each, and Klopf starts
/// nothing and makes no folder.
#[tokio::test]
async fn without_the_programs_nothing_is_started() {
    let w = world(Duration::from_secs(10)).await;
    // A folder named like a program, and a file that may not be run, are not programs.
    std::fs::create_dir(w.bin.path().join("claude")).unwrap();
    std::fs::write(w.bin.path().join("codex"), "#!/bin/sh\nexit 0\n").unwrap();
    let card = w.card().await;
    for command in ["claude", "opencode", "codex"] {
        assert!(row(&card, command).contains(text::WRITER_NOT_FOUND), "{command}: {card}");
    }
    let card = w.check().await;
    assert!(card.contains(text::WRITERS_CHECKED) && !card.contains(text::WRITER_ASKING), "{card}");
    assert!(!w.d.shared().data_dir.join("write").join("ask").exists());

    // A folder of the PATH that is not written from the root is not searched.
    w.d.shared().writers.look_in("relative/bin:.", Duration::from_secs(10));
    assert!(row(&w.card().await, "claude").contains(text::WRITER_NOT_FOUND));
}

/// Before the first-run setup the page is the setup, and Klopf asks no program.
#[tokio::test]
async fn before_the_setup_no_program_is_asked() {
    let d = start(&MemoryLookup::new()).await;
    let bin = tempfile::tempdir().unwrap();
    let notes = tempfile::tempdir().unwrap();
    d.shared().writers.look_in(bin.path(), Duration::from_secs(10));
    let w = World { d, bin, notes };
    w.stand_in("claude", "exit 0");
    let (status, html) = page(&w.d, "/advanced").await;
    assert_eq!(status, StatusCode::OK);
    assert!(!html.contains(r#"id="writers-card""#), "the setup comes first");
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(w.starts("claude").is_empty());
}
