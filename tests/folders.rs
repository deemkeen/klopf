//! SPEC-UI, U8: the folders with a contact as a file manager, in a window over the
//! conversation. Left the folders, right what is in the chosen one. Ben shares a folder with
//! Anna and Anna one with Ben; Ben looks into both, gets a file from Anna's, and stops
//! sharing his own with ✕.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use klopf::{
    daemon::grants::{self, CreateGrant, Until},
    http::{html::esc, text},
    proto::msg::now,
    store::{FetchState, Grant, GrantDirection, GrantState},
};

struct World {
    ben: TestDaemon,
    anna: TestDaemon,
    _base: tempfile::TempDir,
}

async fn world() -> World {
    let (ben, anna, _lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    ben.shared().store.set_verified(&anna.id().to_string(), &now()).unwrap();
    anna.shared().store.set_verified(&ben.id().to_string(), &now()).unwrap();
    let base = tempfile::Builder::new().prefix("klopf-folders").tempdir().unwrap();
    World { ben, anna, _base: base }
}

fn folder(base: &Path, name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = base.canonicalize().unwrap().join(name);
    for (path, body) in files {
        let p = root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
    root
}

/// `from` shares `root` as `label` with all of `to`'s agents, as the person.
fn share(from: &TestDaemon, to: &TestDaemon, label: &str, root: &Path) -> Grant {
    let req = CreateGrant {
        agent: None,
        contact: to.id().to_string(),
        to_agent: "*".into(),
        label: label.into(),
        folder: root.to_string_lossy().into_owned(),
        exceptions: vec![],
        until: Until::Days(30),
        ask_in_return: false,
    };
    grants::create(from.shared(), req).unwrap().unwrap().grant
}

#[tokio::test]
async fn the_folders_window_shows_both_sides_gets_a_file_and_stops_a_share() {
    let w = world().await;
    let anna_id = w.anna.id().to_string();
    let url = format!("/contacts/{anna_id}/folders");

    // Nothing shared yet: the window says what to do.
    let (_, html) = page(&w.ben, &url).await;
    assert!(html.contains("Folders with Anna"), "{html}");
    assert!(html.contains(&esc(&text::folders_empty("Anna"))), "{html}");
    assert!(html.contains("share?back=folders") && html.contains(&format!("/contacts/{anna_id}/ask")), "{html}");
    // The conversation opens it from its head.
    let (_, talk) = page(&w.ben, &format!("/contacts/{anna_id}")).await;
    assert!(talk.contains(&format!(r#"href="/contacts/{anna_id}/folders">Folders</a>"#)), "{talk}");

    let photos = folder(w._base.path(), "photos", &[("trip/beach.txt", "sand"), ("list.txt", "x")]);
    let mine = share(&w.ben, &w.anna, "photos", &photos);
    let projects = folder(w._base.path(), "projects", &[("reports/q4.txt", "Q4"), ("notes.md", "notes")]);
    share(&w.anna, &w.ben, "projects", &projects);
    let ben = w.ben.shared();
    let arrived = || !ben.store.grants(GrantDirection::Received, None).unwrap().is_empty();
    assert!(eventually(5, arrived).await, "Anna's share did not arrive");
    let theirs = ben.store.grants(GrantDirection::Received, None).unwrap().remove(0);

    // The first folder of Ben's is open: what Anna sees in it, folders first.
    let (_, html) = page(&w.ben, &url).await;
    assert!(html.contains("You share") && html.contains("Anna shares with you"), "{html}");
    assert!(html.contains(&esc(&text::fm_they_see("Anna"))), "{html}");
    let (trip, list) = (html.find(">trip<").unwrap(), html.find(">list.txt<").unwrap());
    assert!(trip < list, "folders come first");
    assert!(html.contains("Stop sharing photos"), "{html}");

    // Anna's folder, listed from her computer, and a folder in it.
    let at = format!("{url}?f=theirs:{}", theirs.id);
    let (_, html) = page(&w.ben, &at).await;
    assert!(html.contains(">reports<") && html.contains(">notes.md<"), "{html}");
    assert!(html.contains(">Get<"), "{html}");
    let (_, html) = page(&w.ben, &format!("{at}&dir=reports")).await;
    assert!(html.contains(">q4.txt<") && html.contains(text::POINT_UP), "{html}");
    // A path that leaves the folder is the top of it.
    let (_, html) = page(&w.ben, &format!("{at}&dir=../../etc")).await;
    assert!(html.contains(">notes.md<"), "{html}");

    // "Get": the file comes over, and the row says so.
    let token = ben.token().to_owned();
    let fields = [
        ("token", token.as_str()),
        ("grant", theirs.id.as_str()),
        ("file", "notes.md"),
        ("f", &format!("theirs:{}", theirs.id)),
    ];
    let (status, _) = post_form(&w.ben, &format!("{url}/get"), &fields).await;
    assert!(status.is_success());
    let done = || ben.store.fetches(Some(&anna_id), 10).unwrap().iter().any(|f| f.state == FetchState::Done);
    assert!(eventually(10, done).await, "the file did not arrive");
    let (_, html) = page(&w.ben, &at).await;
    assert!(html.contains(text::FETCHED_HERE) && html.contains(text::SHOW_IN_FOLDER), "{html}");

    // ✕ asks once, then the share ends and Anna's Klopf learns of it.
    let stop = [("token", token.as_str()), ("grant", mine.id.as_str())];
    let (_, html) = post_form(&w.ben, &format!("{url}/stop"), &stop).await;
    assert!(html.contains(&esc(&text::stop_sharing_ask("photos", "Anna"))), "{html}");
    assert_eq!(ben.store.given_grant(&mine.id).unwrap().unwrap().state, GrantState::Active);
    let yes = [("token", token.as_str()), ("grant", mine.id.as_str()), ("step", "do")];
    let (_, html) = post_form(&w.ben, &format!("{url}/stop"), &yes).await;
    assert!(html.contains(&esc(&text::share_ended("photos"))), "{html}");
    assert!(!html.contains("Stop sharing photos"), "{html}");
    assert_ne!(ben.store.given_grant(&mine.id).unwrap().unwrap().state, GrantState::Active);
    let anna = w.anna.shared();
    let gone =
        || anna.store.grants(GrantDirection::Received, None).unwrap().iter().all(|g| g.state != GrantState::Active);
    assert!(eventually(5, gone).await, "Anna's Klopf still shows the share");

    // ✕ is only on Ben's own folders: a stop of Anna's share changes nothing.
    let theirs_stop = [("token", token.as_str()), ("grant", theirs.id.as_str()), ("step", "do")];
    post_form(&w.ben, &format!("{url}/stop"), &theirs_stop).await;
    let still = ben.store.grants(GrantDirection::Received, None).unwrap();
    assert!(still.iter().any(|g| g.id == theirs.id && g.state == GrantState::Active));
}

#[tokio::test]
async fn sharing_from_the_window_comes_back_to_it() {
    let w = world().await;
    let anna_id = w.anna.id().to_string();
    let (_, html) = page(&w.ben, &format!("/contacts/{anna_id}/share?back=folders")).await;
    assert!(html.contains(r#"name="back" value="folders""#), "{html}");
}
