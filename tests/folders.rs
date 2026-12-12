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
    assert!(html.contains("folders?mode=share") && html.contains("folders?mode=ask"), "{html}");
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
    let anna = w.anna.shared();
    let listings =
        || anna.store.events(None, 100).unwrap().iter().filter(|e| e.kind == "list").map(|e| e.count).sum::<u64>();
    page(&w.ben, &at).await;
    let before = listings();
    let (status, html) = post_form(&w.ben, &format!("{url}/get"), &fields).await;
    assert!(status.is_success());
    // The window says at which state it was made, so the script sees what ends right after.
    let made_at: u64 = html.split(r#"data-rev=""#).nth(1).and_then(|s| s.split('"').next()).unwrap().parse().unwrap();
    let done = || ben.store.fetches(Some(&anna_id), 10).unwrap().iter().any(|f| f.state == FetchState::Done);
    assert!(eventually(10, done).await, "the file did not arrive");
    let told = || html.contains(text::FETCHED_HERE) || ben.rev() > made_at;
    assert!(eventually(5, told).await, "the end of the fetch reloads the window");
    // Shown again by the script or after "Get", Anna's computer is not asked once more: her
    // open window would reload and ask back, without an end.
    let html = live_page(&w.ben, &at).await;
    assert!(html.contains(text::FETCHED_HERE) && html.contains(text::SHOW_IN_FOLDER), "{html}");
    assert_eq!(listings(), before);
    let (_, html) = page(&w.ben, &at).await;
    assert_eq!(listings(), before + 1);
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
async fn a_folder_is_shared_from_the_window_without_a_chat() {
    let w = world().await;
    let anna_id = w.anna.id().to_string();
    let url = format!("/contacts/{anna_id}/folders");
    let root = folder(w._base.path(), "Receipts 2026", &[("a.pdf", "%PDF"), ("b/c.pdf", "%PDF")]);
    let parent = root.parent().unwrap().to_string_lossy().into_owned();

    // The chooser lists the folders where it stands, each to open or to choose.
    let (_, html) = page(&w.ben, &format!("{url}?mode=share&browse={parent}")).await;
    assert!(html.contains(&esc(&text::share_with("Anna"))), "{html}");
    assert!(html.contains(">Receipts 2026<") && html.contains(text::SHARE_THIS_FOLDER), "{html}");
    // Chosen: its name, what it holds, how long.
    let pick = root.to_string_lossy().into_owned();
    let (_, html) = page(&w.ben, &format!("{url}?mode=share&pick={}", pick.replace(' ', "%20"))).await;
    assert!(html.contains(r#"value="receipts-2026""#) && html.contains("2 files"), "{html}");

    // A bad name is told, and the form stays.
    let token = w.ben.shared().token().to_owned();
    let bad = [("token", token.as_str()), ("pick", pick.as_str()), ("label", "Bad Name"), ("until", "90")];
    let (_, html) = post_form(&w.ben, &format!("{url}/share"), &bad).await;
    assert!(html.contains(r#"value="Bad Name""#) && html.contains(r#"value="90" checked"#), "{html}");
    assert!(w.ben.shared().store.grants(GrantDirection::Given, None).unwrap().is_empty());

    let good = [("token", token.as_str()), ("pick", pick.as_str()), ("label", "receipts"), ("until", "90")];
    let (_, html) = post_form(&w.ben, &format!("{url}/share"), &good).await;
    assert!(html.contains(&esc(&text::shared_folder("Anna"))), "{html}");
    let given = w.ben.shared().store.grants(GrantDirection::Given, None).unwrap();
    assert_eq!(given.len(), 1);
    assert_eq!((given[0].label.as_str(), given[0].state), ("receipts", GrantState::Active));
    assert!(given[0].expires_at.is_some());
    // The window opens at it.
    assert!(html.contains(&esc(&text::fm_they_see("Anna"))) && html.contains(">a.pdf<"), "{html}");
}

#[tokio::test]
async fn the_paper_clip_shares_a_folder_and_comes_back_to_it() {
    let w = world().await;
    let anna_id = w.anna.id().to_string();
    let url = format!("/contacts/{anna_id}/folders");
    let (_, talk) = page(&w.ben, &format!("/contacts/{anna_id}")).await;
    assert!(talk.contains(&format!(r#"class="note__clip" href="{url}?mode=point""#)), "{talk}");

    let root = folder(w._base.path(), "Receipts", &[("a.pdf", "%PDF")]);
    let pick = root.to_string_lossy().into_owned();
    let (_, html) = page(&w.ben, &format!("{url}?mode=share&back=point&pick={pick}")).await;
    assert!(html.contains(r#"name="back" value="point""#), "{html}");
    let token = w.ben.shared().token().to_owned();
    let fields = [("token", token.as_str()), ("pick", pick.as_str()), ("label", "receipts"), ("back", "point")];
    let (_, html) = post_form(&w.ben, &format!("{url}/share"), &fields).await;
    assert!(html.contains(&esc(&text::point_title("Anna"))), "{html}");
    assert!(html.contains("?attach=receipts/a.pdf#note"), "{html}");
}

#[tokio::test]
async fn the_contacts_list_leads_to_everything_about_a_contact() {
    let w = world().await;
    let anna_id = w.anna.id().to_string();
    let (_, html) = page(&w.ben, "/contacts").await;
    assert!(html.contains(&format!(r#"href="/contacts/{anna_id}/advanced" aria-label="Manage Anna""#)), "{html}");
}

#[tokio::test]
async fn the_person_asks_for_a_folder_with_a_note() {
    let w = world().await;
    let anna_id = w.anna.id().to_string();
    // Without agents, the old ask page is the window's ask.
    let (_, html) = page(&w.ben, &format!("/contacts/{anna_id}/ask")).await;
    assert!(html.contains(&esc(&text::ask_for_folder_title("Anna"))), "{html}");
    assert!(html.contains(text::ASK_FOLDER_WORDS) && !html.contains("_person"), "{html}");

    let token = w.ben.shared().token().to_owned();
    let fields = [("token", token.as_str()), ("note", "Could you share the receipts?")];
    let (_, html) = post_form(&w.ben, &format!("/contacts/{anna_id}/folders/ask"), &fields).await;
    assert!(html.contains(&esc(&text::folder_asked("Anna"))), "{html}");
    let ben_id = w.ben.id().to_string();
    let anna = w.anna.shared();
    let arrived =
        || anna.store.person_notes(&ben_id, "").unwrap().iter().any(|m| m.text == "Could you share the receipts?");
    assert!(eventually(5, arrived).await, "the note did not arrive");
}
