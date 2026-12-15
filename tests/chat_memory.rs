//! CHAT-SPEC, C8: what is left of "Ask Klopf" after a restart. The cards are, each made from
//! the state of then, and whose tool was in the making with its draft; nothing that was
//! typed is, and no program starts again. "Clear my questions" forgets the cards and no
//! draft.

mod common;

use common::*;
use klopf::{
    daemon::{
        chat::{AgentAt, Intent, Outcome, Place, Said, Step, Turn, UseOutcome, memory},
        grants::{self, CreateGrant, Until},
        work, writing,
    },
    http::{html::esc, text},
    proto::msg::now,
    store::{Grant, GrantDirection, GrantState},
};
use reqwest::{Method, StatusCode};

const KEY: &str = "chat.turns";

async fn say(d: &TestDaemon, fields: &[(&str, &str)]) -> String {
    let mut all = vec![("token", d.shared().token())];
    all.extend_from_slice(fields);
    let (status, html) = post_form(d, "/chat", &all).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    html
}

async fn chat(d: &TestDaemon) -> String {
    page(d, "/").await.1
}

fn turns(d: &TestDaemon) -> Vec<Turn> {
    d.shared().chat.turns()
}

fn last(d: &TestDaemon) -> Step {
    turns(d).last().expect("a turn").step.clone()
}

/// The last turn and its card.
fn card(html: &str) -> &str {
    html.split(r#"id="last""#).nth(1).expect("a last turn").split(r#"class="askbox""#).next().unwrap()
}

/// Whether `words` stand in any file of the daemon.
fn on_disk(d: &TestDaemon, words: &str) -> bool {
    fn below(dir: &std::path::Path, words: &[u8]) -> bool {
        std::fs::read_dir(dir).unwrap().flatten().any(|e| {
            let path = e.path();
            if path.is_dir() {
                return below(&path, words);
            }
            std::fs::read(&path).is_ok_and(|b| b.windows(words.len()).any(|w| w == words))
        })
    }
    below(d.dir.path(), words.as_bytes())
}

/// Anna and Ben, linked; Ben shares a folder "berichte" with one file.
async fn two() -> (TestDaemon, TestDaemon, iroh::address_lookup::memory::MemoryLookup, Grant, tempfile::TempDir) {
    let (anna, ben, lookup) = start_pair().await;
    set_up(&anna, "Anna", "Office Mac");
    set_up(&ben, "Ben", "Bürorechner");
    link_by_invite(&anna, &ben).await;
    let base = tempfile::Builder::new().prefix("memory").tempdir().unwrap();
    let root = base.path().canonicalize().unwrap().join("berichte");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("november.csv"), "a;b").unwrap();
    let req = CreateGrant {
        agent: None,
        contact: anna.id().to_string(),
        to_agent: "*".into(),
        label: "berichte".into(),
        folder: root.to_string_lossy().into_owned(),
        exceptions: vec![],
        until: Until::Days(30),
        ask_in_return: false,
    };
    let grant = grants::create(ben.shared(), req).unwrap().unwrap().grant;
    let has = || {
        let got = anna.shared().store.grants(GrantDirection::Received, None).unwrap();
        got.iter().any(|g| g.id == grant.id && g.state == GrantState::Active)
    };
    assert!(eventually(15, has).await, "the share arrived");
    (anna, ben, lookup, grant, base)
}

#[tokio::test]
async fn the_cards_come_back_from_the_state_of_now_and_no_word_does() {
    let (anna, ben, lookup, grant, _base) = two().await;
    let id = ben.id().to_string();
    say(&anna, &[("q", "Was hat Ben für mich freigegeben? mirabelle-1")]).await;
    let place = Place { who: id.clone(), grant: grant.id.clone(), dir: String::new() };
    say(&anna, &[("who", &id), ("grant", &grant.id), ("dir", ""), ("open", "")]).await;
    assert_eq!(last(&anna), Step::Folder(place.clone()));
    say(&anna, &[("q", "mirabelle-2 blabla")]).await;
    say(&anna, &[("q", "Was darf Ben hier? mirabelle-3")]).await;
    let before: Vec<String> = turns(&anna).into_iter().map(|t| t.at).collect();

    let anna = restart(anna, &lookup).await;
    let after = turns(&anna);
    let steps: Vec<Step> = after.iter().map(|t| t.step.clone()).collect();
    // The sentence nobody understood left nothing.
    assert_eq!(
        steps,
        [
            Step::Show(Intent::Files, Some(id.clone())),
            Step::Folder(place.clone()),
            Step::Show(Intent::AccessHere, Some(id.clone()))
        ]
    );
    assert!(after.iter().all(|t| t.said == Said::Kept && before.contains(&t.at)));
    assert!(!on_disk(&anna, "mirabelle"));
    let html = chat(&anna).await;
    assert!(html.contains(text::CHAT_BEFORE_RESTART) && !html.contains(text::CHAT_SINCE_RESTART), "{html}");
    assert!(html.contains(&esc(&text::chat_did_for(text::CHAT_DO_FILES, "Ben"))), "named as its button: {html}");
    assert!(card(&html).contains(&esc(&text::chat_here_of("Ben"))), "the last card in full: {html}");

    // An earlier card comes back on its button, as it is now: the share ended meanwhile.
    grants::end(ben.shared(), &grant.id).unwrap().unwrap();
    let ended = || {
        let got = anna.shared().store.grants(GrantDirection::Received, None).unwrap();
        !got.iter().any(|g| g.id == grant.id && g.state == GrantState::Active)
    };
    assert!(eventually(15, ended).await, "the end of the share arrived");
    assert!(html.contains(&esc(&text::chat_show_now_what(&text::chat_did_for(text::CHAT_DO_FILES, "Ben")))));
    let html = say(&anna, &[("do", "files"), ("who", &id)]).await;
    assert!(html.contains(text::CHAT_SINCE_RESTART) && !card(&html).contains("berichte"), "{html}");
    // So does the folder itself: no list, and no button to open what is no more.
    anna.shared().chat.did(Said::Open(place.clone()), Step::Folder(place));
    let anna = restart(anna, &lookup).await;
    let html = chat(&anna).await;
    assert!(card(&html).contains(text::CHAT_SHARE_GONE) && !card(&html).contains(r#"name="open""#), "{html}");
}

#[tokio::test]
async fn clearing_and_unlinking_forget_for_good() {
    let (anna, ben, lookup, _grant, _base) = two().await;
    let id = ben.id().to_string();
    let beside = format!("/contacts/{id}/klopf");
    let token = anna.shared().token().to_owned();
    say(&anna, &[("do", "files"), ("who", &id)]).await;
    say(&anna, &[("do", "contacts")]).await;
    post_form(&anna, &beside, &[("token", &token), ("q", "Was darf Ben?")]).await;
    let held = |d: &TestDaemon, key: &str| d.shared().store.setting(key).unwrap();
    assert!(held(&anna, KEY).is_some() && held(&anna, &format!("{KEY}/{id}")).is_some());

    // Beside Ben's conversation, and in "Ask Klopf": each on its own button.
    let anna = restart(anna, &lookup).await;
    let token = anna.shared().token().to_owned();
    assert_eq!(anna.shared().asides.held(&id).expect("kept").turns().len(), 1);
    post_form(&anna, &format!("{beside}/clear"), &[("token", &token)]).await;
    assert!(held(&anna, &format!("{KEY}/{id}")).is_none() && held(&anna, KEY).is_some());
    post_form(&anna, &beside, &[("token", &token), ("q", "Was darf Ben?")]).await;

    // Ben is a contact no more: after a restart nothing is about Ben, and the rest is there.
    let (status, _) = api(&anna, Method::DELETE, &format!("/contacts/{id}"), None).await;
    assert!(status.is_success(), "{status}");
    let anna = restart(anna, &lookup).await;
    assert_eq!(turns(&anna).iter().map(|t| t.step.clone()).collect::<Vec<_>>(), [Step::Show(Intent::Contacts, None)]);
    assert!(anna.shared().asides.held(&id).is_none() && held(&anna, &format!("{KEY}/{id}")).is_none());

    let token = anna.shared().token().to_owned();
    let (_, html) = post_form(&anna, "/chat/clear", &[("token", &token)]).await;
    assert!(html.contains(text::CHAT_QUESTION) && held(&anna, KEY).is_none());
    let anna = restart(anna, &lookup).await;
    assert!(turns(&anna).is_empty());

    // What is older than a week is nothing, also while Klopf runs; and a text of a later
    // Klopf or a broken one is no reason not to start.
    let old = (chrono::Utc::now() - chrono::Duration::days(memory::DAYS + 1)).to_rfc3339();
    let line = format!(r#"{{"v":1,"turns":[{{"at":"{old}","card":"help"}},{{"at":"{}","card":"contacts"}}]}}"#, now());
    anna.shared().store.set_setting(KEY, &line).unwrap();
    let anna = restart(anna, &lookup).await;
    assert_eq!(turns(&anna).len(), 1);
    memory::prune(anna.shared()).unwrap();
    say(&anna, &[("do", "contacts")]).await;
    assert!(!held(&anna, KEY).unwrap().contains("help"));
    anna.shared().store.set_setting(KEY, "{broken").unwrap();
    let anna = restart(anna, &lookup).await;
    assert!(turns(&anna).is_empty() && chat(&anna).await.contains(text::CHAT_QUESTION));
}

#[tokio::test]
async fn a_tool_in_the_making_goes_on_with_its_draft_and_a_sent_one_is_not_sent_again() {
    let (ben, anna, lookup) = start_pair().await;
    set_up(&ben, "Ben", "Bürorechner");
    set_up(&anna, "Anna", "Office Mac");
    link_by_invite(&ben, &anna).await;
    let (ben_id, anna_id) = (ben.id().to_string(), anna.id().to_string());
    ben.shared().store.set_verified(&anna_id, &now()).unwrap();
    anna.shared().store.set_verified(&ben_id, &now()).unwrap();
    let may = Some(serde_json::json!({ "mayPropose": true }));
    assert_eq!(api(&anna, Method::PATCH, &format!("/contacts/{ben_id}"), may).await.0, StatusCode::OK);
    let programs = Programs::for_daemon(&ben);
    let thing = serde_json::json!({ "things": [{
        "name": "docker_ps", "kind": "read", "label": "Show the Docker containers",
        "run": ["/bin/sh", "{program}"], "params": {}, "program": "#!/bin/sh\nexec docker ps\n",
        "note": "Assumes docker is installed.",
    }]});
    programs.claude(&thing.to_string(), "");
    let (_, _) = page(&ben, &format!("/contacts/{anna_id}/work")).await;
    let mut html = String::new();
    for _ in 0..75 {
        html = say(&ben, &[("do", "tool"), ("who", &anna_id)]).await;
        if html.contains(r#"value="write:claude""#) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    assert!(html.contains(r#"value="write:claude""#), "Anna's computer did not answer: {html}");
    let draft = |d: &TestDaemon| work::draft(d.shared(), &anna_id).unwrap();
    say(&ben, &[("make", "write:claude"), ("words", "Zeig die Container, zwetschge-4")]).await;
    assert!(eventually(20, || writing::idle(ben.shared()) && !draft(&ben).is_empty()).await);
    say(&ben, &[("make", "describe"), ("words", "noch eins, zwetschge-5")]).await;
    assert_eq!(programs.starts("claude"), 1);

    // Klopf restarts in the middle of it: the tool for Anna is there with its draft, the
    // words not used yet are gone, and no program started.
    let ben = restart(ben, &lookup).await;
    let making = ben.shared().chat.making().expect("still in the making");
    assert!(making.who.as_deref() == Some(&anna_id) && making.words.is_empty());
    assert!(!on_disk(&ben, "zwetschge-5"));
    // Anna's computer has not said yet what Ben may do there: the draft is shown all the
    // same, and the card goes on by itself.
    let html = chat(&ben).await;
    assert!(card(&html).contains("Show the Docker containers"), "{}", card(&html));
    let reviews = || async { card(&chat(&ben).await).contains(r#"name="make" value="review""#) };
    for _ in 0..75 {
        if reviews().await {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    assert!(reviews().await, "the tool goes on");
    let html = chat(&ben).await;
    assert!(card(&html).contains("Show the Docker containers"), "{}", card(&html));
    assert!(writing::idle(ben.shared()) && programs.starts("claude") == 1, "nothing is started anew");

    // The whole proposal is looked at again after a restart, and goes once.
    let _ = say(&ben, &[("make", "review")]).await;
    let ben = restart(ben, &lookup).await;
    assert_eq!(last(&ben), Step::Review);
    let html = chat(&ben).await;
    let version = card(&html).split_once(r#"name="version" value=""#).expect("a version").1.split('"').next().unwrap();
    let sent = |d: &TestDaemon| {
        let all = work::requests(d.shared(), &anna_id).unwrap();
        all.iter().filter(|r| matches!(r.asked, work::Asked::Propose(_) | work::Asked::Change(_))).count()
    };
    let version = version.to_owned();
    // Before Anna's computer answered nothing goes, and the draft stays.
    let html = say(&ben, &[("make", "send"), ("version", &version)]).await;
    let heard = || klopf::daemon::agents::known_agents(ben.shared(), anna.id()).is_some();
    let html = if last(&ben) == Step::Sent(Outcome::Went) {
        html
    } else {
        assert!(sent(&ben) == 0 && !draft(&ben).is_empty());
        assert!(eventually(15, heard).await);
        say(&ben, &[("make", "send"), ("version", &version)]).await
    };
    assert_eq!((last(&ben), sent(&ben)), (Step::Sent(Outcome::Went), 1), "{}", card(&html));
    let ben = restart(ben, &lookup).await;
    assert_eq!((last(&ben), sent(&ben)), (Step::Sent(Outcome::Went), 1));
    assert!(chat(&ben).await.contains(text::CHAT_SENT_TITLE));
    // The button of the page from before: nothing goes a second time.
    say(&ben, &[("make", "send"), ("version", &version)]).await;
    assert!(last(&ben) != Step::Sent(Outcome::Went) && sent(&ben) == 1, "{:?}", last(&ben));
}

#[tokio::test]
async fn an_agent_in_the_making_is_found_again_and_a_waiting_sentence_is_not_asked_again() {
    let (anna, ben, lookup, _grant, _base) = two().await;
    let shared = anna.shared();
    klopf::daemon::agents::add(shared, "uhr", "").unwrap().unwrap();
    say(&anna, &[("agent", "view:uhr")]).await;
    shared.chat.did(Said::Kept, Step::Agent(AgentAt::Used(UseOutcome::Used)));
    // A program that leads still reads when Klopf stops.
    let programs = Programs::for_daemon(&anna);
    programs.claude(r#"{"intent":"contacts","contact_hint":"","say":""}"#, "sleep 30");
    let lead = [("token", shared.token()), ("lead", "claude")];
    assert_eq!(post_form(&anna, "/chat/lead", &lead).await.0, StatusCode::OK);
    let typed = [("token", shared.token()), ("q", "wer ist alles da quitte-6")];
    let _ = tokio::time::timeout(std::time::Duration::from_secs(3), post_form(&anna, "/chat", &typed)).await;
    assert!(eventually(10, || programs.starts("claude") == 1).await);
    assert!(matches!(last(&anna), Step::Asked(_)), "{:?}", last(&anna));

    let anna = restart(anna, &lookup).await;
    assert!(writing::idle(anna.shared()) && anna.shared().chat.waits_for().is_none());
    assert_eq!(last(&anna), Step::Agent(AgentAt::Used(UseOutcome::Used)));
    assert_eq!(anna.shared().chat.agent_on().as_deref(), Some("uhr"));
    assert!(chat(&anna).await.contains("uhr") && !on_disk(&anna, "quitte-6"));
    assert_eq!(programs.starts("claude"), 1);
    drop(ben);
}

/// CHAT-IMPROVE-SPEC, I4: who is a contact no more is forgotten at the next clean-up, not only
/// at a restart. Two computers are named Ben, so a name tells nobody apart.
#[tokio::test]
async fn the_regular_clean_up_forgets_one_ben_and_keeps_the_other() {
    let (anna, ben, lookup, grant, _base) = two().await;
    let other = start(&lookup).await;
    set_up(&other, "Ben", "Laptop");
    link_by_invite(&anna, &other).await;
    let (gone, stays) = (ben.id().to_string(), other.id().to_string());
    let token = anna.shared().token().to_owned();
    for who in [&gone, &stays] {
        say(&anna, &[("do", "files"), ("who", who)]).await;
        post_form(&anna, &format!("/contacts/{who}/klopf"), &[("token", &token), ("q", "Was darf Ben?")]).await;
    }
    say(&anna, &[("do", "contacts")]).await;
    say(&anna, &[("do", "tool"), ("who", &gone)]).await;
    say(&anna, &[("make", "describe"), ("words", "Zeig die Container")]).await;
    say(&anna, &[("who", &gone), ("grant", &grant.id), ("dir", ""), ("open", "")]).await;
    let shared = anna.shared();
    assert!(shared.chat.seen().is_some() && shared.chat.making().is_some());
    let draft = || work::draft(shared, &gone).unwrap();
    let draft_before = draft();

    let (status, _) = api(&anna, Method::DELETE, &format!("/contacts/{gone}"), None).await;
    assert!(status.is_success(), "{status}");
    memory::prune(shared).unwrap();
    let left = [Step::Show(Intent::Files, Some(stays.clone())), Step::Show(Intent::Contacts, None)];
    let steps = |d: &TestDaemon| turns(d).into_iter().map(|t| t.step).collect::<Vec<_>>();
    assert_eq!(steps(&anna), left);
    assert!(shared.chat.seen().is_none() && shared.chat.making().is_none());
    assert!(shared.asides.held(&gone).is_none() && shared.asides.held(&stays).is_some());
    assert_eq!(draft(), draft_before, "no draft is touched");
    let kept = |d: &TestDaemon| d.shared().store.setting(KEY).unwrap().unwrap();
    let once = kept(&anna);
    assert!(!once.contains(&gone));
    assert!(shared.store.setting(&format!("{KEY}/{gone}")).unwrap().is_none());
    assert!(!chat(&anna).await.contains(&esc(&text::chat_go_on_with(Some("Ben")))));
    memory::prune(shared).unwrap();
    assert_eq!(kept(&anna), once, "again changes nothing");
    assert!(writing::idle(shared));

    let anna = restart(anna, &lookup).await;
    assert_eq!((steps(&anna), kept(&anna)), (left.to_vec(), once));
    drop((ben, other));
}

/// When every card is too old, nothing offers to go on with a tool; its draft stays where
/// drafts are.
#[tokio::test]
async fn an_old_conversation_offers_nothing_to_go_on_with() {
    let (anna, ben, lookup, _grant, _base) = two().await;
    let id = ben.id().to_string();
    let saved = |age: chrono::Duration| {
        let at = (chrono::Utc::now() - age).to_rfc3339();
        format!(r#"{{"v":1,"turns":[{{"at":"{at}","card":"tool","who":"{id}"}}],"tool":{{"who":"{id}"}}}}"#)
    };
    let days = chrono::Duration::days(memory::DAYS);
    anna.shared().store.set_setting(KEY, &saved(days + chrono::Duration::minutes(1))).unwrap();
    let anna = restart(anna, &lookup).await;
    assert!(anna.shared().chat.making().is_none() && turns(&anna).is_empty());

    // It grows too old while Klopf runs.
    anna.shared().store.set_setting(KEY, &saved(days - chrono::Duration::seconds(6))).unwrap();
    let anna = restart(anna, &lookup).await;
    assert!(anna.shared().chat.making().is_some(), "still kept");
    let gone = || {
        memory::prune(anna.shared()).unwrap();
        turns(&anna).is_empty()
    };
    assert!(eventually(15, gone).await);
    assert!(anna.shared().chat.making().is_none() && anna.shared().store.setting(KEY).unwrap().is_none());
    let html = chat(&anna).await;
    assert!(!html.contains(&esc(&text::chat_go_on_with(Some("Ben")))), "{html}");
    let (status, _) = page(&anna, &format!("/contacts/{id}/work")).await;
    assert_eq!(status, StatusCode::OK);
    drop(ben);
}
