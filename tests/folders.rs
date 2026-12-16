//! SPEC-UI, U8: the folders with a contact as a file manager, in a window over the
//! conversation. Left the folders, right what is in the chosen one. Ben shares a folder with
//! Anna and Anna one with Ben; Ben looks into both, gets a file from Anna's, and stops
//! sharing his own with ✕.

mod common;

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use common::*;
use klopf::{
    daemon::{
        agents,
        grants::{self, CreateGrant, Until},
    },
    http::{html::esc, text},
    proto::msg::now,
    store::{ALL, FetchState, Grant, GrantDirection, GrantState},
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
    let bad = [("token", token.as_str()), ("pick", pick.as_str()), ("label", "§§"), ("until", "90")];
    let (_, html) = post_form(&w.ben, &format!("{url}/share"), &bad).await;
    assert!(html.contains(r#"value="§§""#) && html.contains(r#"value="90" checked"#), "{html}");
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

/// "Ask for a folder" in the window of `from`.
async fn ask_for_folder(from: &TestDaemon, to: &TestDaemon, words: &str) -> String {
    let fields = [("token", from.shared().token()), ("mode", "ask"), ("note", words)];
    post_form(from, &format!("/contacts/{}/folders/ask", to.id()), &fields).await.1
}

/// The question is a decision that waits for the other person, below the words of the note.
#[tokio::test]
async fn a_person_asks_for_a_folder_and_the_other_answers_with_a_button() {
    let w = world().await;
    let (ben_id, anna_id) = (w.ben.id().to_string(), w.anna.id().to_string());
    let (ben, anna) = (w.ben.shared(), w.anna.shared());
    let html = ask_for_folder(&w.ben, &w.anna, "The photos of the trip, please?").await;
    assert!(html.contains(&esc(&text::folder_asked("Anna"))), "{html}");
    assert!(eventually(10, || anna.store.open_asks().unwrap().len() == 1).await, "Anna's Klopf holds the question");

    // The words are the note, once; below them Klopf's question with both ways on.
    let talk = format!("/contacts/{ben_id}");
    let (_, html) = page(&w.anna, &talk).await;
    assert!(html.contains("The photos of the trip, please?"), "{html}");
    assert!(html.contains(&esc(&text::asks_you_for_folder("Ben"))), "{html}");
    assert!(html.contains(&format!(r#"href="/contacts/{ben_id}/folders?mode=share">{}</a>"#, text::CHOOSE_A_FOLDER)));
    let (_, home) = page(&w.anna, "/").await;
    assert!(home.contains(&esc(&text::klopf_waits_in("Ben", 1))), "{home}");
    let (_, sheet) = page(&w.anna, &format!("{talk}/sheet")).await;
    assert!(!sheet.contains("_person"), "{sheet}");

    // Asked again while it is open: another note, the same one question.
    ask_for_folder(&w.ben, &w.anna, "Still there?").await;
    assert!(eventually(10, || anna.store.person_notes(&ben_id, "").unwrap().len() == 2).await);
    assert_eq!(anna.store.open_asks().unwrap().len(), 1);

    // "Not now" ends it here, and Ben is told nothing.
    let seq = anna.store.open_asks().unwrap()[0].seq;
    let fields = [("token", anna.token()), ("back", talk.as_str())];
    post_form(&w.anna, &format!("/waiting/incoming/{seq}/dismiss"), &fields).await;
    let (_, html) = page(&w.anna, &talk).await;
    assert!(!html.contains(&esc(&text::asks_you_for_folder("Ben"))), "{html}");

    // Asked anew, and answered by sharing a folder.
    ask_for_folder(&w.ben, &w.anna, "One more time?").await;
    assert!(eventually(10, || anna.store.open_asks().unwrap().len() == 1).await);
    let photos = folder(w._base.path(), "photos", &[("beach.txt", "sand")]);
    share(&w.anna, &w.ben, "photos", &photos);
    assert!(anna.store.open_asks().unwrap().is_empty(), "the folder is the answer");

    // A plain note asks for nothing.
    let c = ben.store.contact(&anna_id).unwrap().unwrap();
    klopf::daemon::messages::send_as_person(ben, &c, "Thank you.", None).unwrap().unwrap();
    assert!(eventually(10, || anna.store.person_notes(&ben_id, "").unwrap().len() == 4).await);
    assert!(anna.store.open_asks().unwrap().is_empty());
}

/// A folder that cannot be shared has no button, and says why before anyone fills in a form.
/// A folder for one agent of the contact, without the long form.
#[tokio::test]
async fn one_agent_can_be_chosen_in_the_window() {
    let w = world().await;
    let anna = w.anna.id().to_string();
    let photos = folder(w._base.path(), "photos", &[("beach.txt", "sand")]);
    let url = format!("/contacts/{anna}/folders?mode=share&pick={}", photos.display());
    let (_, html) = page(&w.ben, &url).await;
    assert!(!html.contains(r#"id="fm-to""#), "Anna shows no agent: {html}");
    agents::add(w.anna.shared(), "tax", "").unwrap().unwrap();
    agents::set_visibility(w.anna.shared(), "tax", &[ALL.into()]).unwrap();
    let mut html = String::new();
    for _ in 0..100 {
        html = page(&w.ben, &url).await.1;
        if html.contains(r#"id="fm-to""#) {
            break;
        }
        agents::agents_within(w.ben.shared(), w.anna.id(), Duration::from_secs(5)).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(html.contains(&format!(r#"<option value="*" selected>{}<"#, esc(&text::share_for_all("Anna")))), "{html}");
    assert!(html.contains(&format!(r#"<option value="tax">{}<"#, text::share_for_one("tax"))), "{html}");
    // "More choices" goes on with the same folder.
    let more = html.split(r#"href=""#).find(|l| l.contains("advanced=1")).unwrap().split('"').next().unwrap();
    let (_, long) = page(&w.ben, &more.replace("&amp;", "&")).await;
    assert!(long.contains(&format!(r#"name="folder" value="{}""#, photos.display())), "{long}");
    assert!(long.contains(r#"name="label" value="photos""#), "{long}");

    let share = async |to: &str, label: &str| {
        let pick = photos.to_str().unwrap();
        let token = w.ben.shared().token();
        let fields = [("token", token), ("pick", pick), ("label", label), ("until", "30"), ("to", to)];
        post_form(&w.ben, &format!("/contacts/{anna}/folders/share"), &fields).await.1
    };
    share("tax", "for-tax").await;
    share("*", "for-all").await;
    share("no agent!", "odd").await;
    let given = w.ben.shared().store.grants(GrantDirection::Given, None).unwrap();
    let to = |label: &str| given.iter().find(|g| g.label == label).map(|g| g.peer_agent.clone());
    assert_eq!((to("for-tax").as_deref(), to("for-all").as_deref()), (Some("tax"), Some("*")));
    // What names no agent is refused, never widened to all of them.
    assert_eq!(to("odd"), None);
}

#[tokio::test]
async fn the_chooser_offers_only_folders_that_can_be_shared() {
    let w = world().await;
    let url = format!("/contacts/{}/folders?mode=share", w.anna.id());
    // Klopf's own folder, one above it, and one beside it.
    let own = w.ben.shared().data_dir.canonicalize().unwrap();
    let why = esc(grants::forbidden_sentence(grants::Forbidden::Klopf));
    for how in ["browse", "pick"] {
        let (_, html) = page(&w.ben, &format!("{url}&{how}={}", own.display())).await;
        assert!(html.contains(&why) && !html.contains(text::SHARE_THIS_FOLDER), "{how}: {html}");
        assert!(!html.contains(r#"id="fm-label""#), "{how}: no form for it");
        assert!(html.contains(text::POINT_UP), "{how}: the way out stays");
    }
    let photos = folder(w._base.path(), "photos", &[("trip/beach.txt", "sand")]);
    let (_, html) = page(&w.ben, &format!("{url}&browse={}", photos.display())).await;
    assert!(html.contains(text::SHARE_THIS_FOLDER) && html.contains(&format!(">{}</a>", text::CHOOSE)), "{html}");
    let (_, html) = page(&w.ben, &format!("{url}&pick={}", photos.display())).await;
    assert!(html.contains(r#"id="fm-label""#), "{html}");

    // An old page may still send it: refused as before, with the reason once.
    let fields = [("token", w.ben.shared().token()), ("pick", own.to_str().unwrap()), ("label", "x"), ("until", "30")];
    let (_, html) = post_form(&w.ben, &format!("/contacts/{}/folders/share", w.anna.id()), &fields).await;
    assert_eq!(html.matches(&why).count(), 1, "{html}");
    assert!(w.ben.shared().store.grants(GrantDirection::Given, None).unwrap().is_empty());
}
