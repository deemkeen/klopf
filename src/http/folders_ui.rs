//! The folders with a contact as a file manager (SPEC-UI, U8): a window over the
//! conversation, the folders on the left, what is in the chosen one on the right.
//!
//! On the left, the folders the person shares with the contact, each with ✕ to stop sharing
//! it and ＋ to share one more, then the folders the contact shares with this computer, with ＋
//! to ask for one. On the right, a folder the person shares shows what the contact sees in it,
//! read here with the same rules as the contact's reads; a folder the contact shares is listed
//! from the contact's computer, and each file has "Get".
//!
//! Nothing new travels: stopping, sharing, asking, listing and fetching are what the sheet, the
//! share page and the agents already do. The window is the conversation page with the window
//! drawn over it, so closing it is a link and it works without the script.

use std::{
    collections::HashMap,
    path::Path as FsPath,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    Form,
    extract::{Path, Query, State},
    http::HeaderMap,
    response::Response,
};
use serde::Deserialize;

use super::{
    conversation::{self, View as Conversation},
    html::{Page, esc, form},
    notes, text,
    ui::{Fields, date, render, stale, token_ok},
};
use crate::{
    daemon::{
        Shared,
        documents::{self, DocError, Target},
        fetches,
        grants::{self, CreateGrant, Until},
        messages,
        peer::PeerError,
        serve, settings, work,
    },
    proto::{
        grant::ALL_AGENTS,
        link::parse_device_id,
        msg::{Entry, EntryKind},
    },
    store::{Contact, ContactState, Fetch, FetchState, Grant, GrantDirection, GrantState, PERSON, valid_agent_name},
};

const LIST_WAIT: Duration = Duration::from_secs(20);
/// How long a listing serves a window that is shown again.
const LISTED_FOR: Duration = Duration::from_secs(60);

/// Which folder is open, and where in it.
#[derive(Debug, Default, Deserialize)]
pub(super) struct FoldersQuery {
    /// `mine:<grant id>` or `theirs:<grant id>`.
    f: Option<String>,
    dir: Option<String>,
    after: Option<String>,
    /// `share`: choose a folder of this computer to share; `ask`: ask the contact for one;
    /// `point`: the paper clip, choose a file of a shared folder for a note.
    mode: Option<String>,
    /// Share mode: `point` when the paper clip led here, so sharing goes back to it.
    back: Option<String>,
    /// Share mode: the folder the chooser stands in, and the one chosen.
    browse: Option<String>,
    pick: Option<String>,
    /// Where the person comes from, where a card led here: `chat` or `klopf`.
    from: Option<String>,
}

impl FoldersQuery {
    pub(super) fn open(f: Option<String>) -> FoldersQuery {
        FoldersQuery { f, ..Default::default() }
    }

    pub(super) fn mode(mode: &str) -> FoldersQuery {
        FoldersQuery { mode: Some(mode.to_owned()), ..Default::default() }
    }
}

/// What the window shows besides the folders.
#[derive(Debug, Default)]
pub(super) struct Shown {
    /// Klopf's sentence, and whether it is good news.
    note: Option<(String, bool)>,
    /// ✕ asked for this folder: "Stop sharing …?"
    ask_stop: Option<String>,
    /// A form shown again: what was typed.
    typed: HashMap<String, String>,
    /// The same view again: a listing from the contact read a moment ago will do.
    live: bool,
}

impl Shown {
    pub(super) fn said(m: impl Into<String>, ok: bool) -> Shown {
        Shown { note: Some((m.into(), ok)), ..Default::default() }
    }
}

/// Which side a folder is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Mine,
    Theirs,
    /// One of the person's, opened with the paper clip to choose a file from.
    Point,
}

impl Side {
    fn key(self) -> &'static str {
        match self {
            Side::Mine => "mine",
            Side::Theirs => "theirs",
            Side::Point => "mine",
        }
    }
}

fn contact_of(shared: &Shared, id: &str) -> anyhow::Result<Option<Contact>> {
    Ok(shared.store.contact(id)?.filter(|c| c.state == ContactState::Accepted))
}

fn base(c: &Contact) -> String {
    format!("/contacts/{}/folders", c.device_id)
}

/// The address of a folder, and a place in it.
fn at(c: &Contact, side: Side, g: &Grant, dir: &str) -> String {
    let mut url = format!("{}?f={}:{}", base(c), side.key(), notes::urlencode(&g.id));
    if side == Side::Point {
        url.push_str("&mode=point");
    }
    if !dir.is_empty() {
        url.push_str(&format!("&dir={}", notes::urlencode(dir)));
    }
    url
}

pub(super) fn active(shared: &Shared, c: &Contact, direction: GrantDirection) -> anyhow::Result<Vec<Grant>> {
    let mut list: Vec<Grant> = shared
        .store
        .grants(direction, Some(&c.device_id))?
        .into_iter()
        .filter(|g| g.state == GrantState::Active)
        .collect();
    list.sort_by(|a, b| a.label.cmp(&b.label).then(a.created_at.cmp(&b.created_at)));
    Ok(list)
}

/// A dir from the query: segments that pass the path rules, or the top.
pub(super) fn clean_dir(dir: Option<&str>) -> String {
    let dir = dir.unwrap_or_default().trim_matches('/');
    if dir.is_empty() || !crate::proto::path::valid_path(dir) { String::new() } else { dir.to_owned() }
}

pub(super) async fn folders_get(
    State(shared): State<Arc<Shared>>,
    Path(id): Path<String>,
    Query(q): Query<FoldersQuery>,
    headers: HeaderMap,
) -> Response {
    // The script reloads the page on a change: the contact is not asked again each time.
    let shown = Shown { live: headers.contains_key("x-klopf-live"), ..Default::default() };
    render(&shared, page(&shared, &id, &q, shown).await)
}

pub(super) async fn folders_post(
    State(shared): State<Arc<Shared>>,
    Path((id, action)): Path<(String, String)>,
    Form(f): Fields,
) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    render(&shared, act(&shared, &id, &action, &f).await)
}

async fn act(shared: &Arc<Shared>, id: &str, action: &str, f: &HashMap<String, String>) -> anyhow::Result<Page> {
    let get = |k: &str| f.get(k).cloned().unwrap_or_default();
    let some = |k: &str| Some(get(k)).filter(|s| !s.is_empty());
    let q = FoldersQuery {
        f: some("f"),
        dir: some("dir"),
        mode: some("mode"),
        pick: some("pick"),
        back: some("back"),
        ..Default::default()
    };
    let Some(c) = contact_of(shared, id)? else { return page(shared, id, &q, Shown::default()).await };
    let shown = match action {
        // ✕, then "Yes, stop".
        "stop" => {
            let grant = shared.store.given_grant(&get("grant"))?.filter(|g| g.contact == c.device_id);
            match grant {
                None => Shown::said(grants::GrantError::NoSuchGrant.to_string(), false),
                Some(g) if get("step") != "do" => Shown { ask_stop: Some(g.id), ..Default::default() },
                Some(g) => match grants::end(shared, &g.id)? {
                    Ok(g) => {
                        // The window moves off the folder that is gone.
                        let q = FoldersQuery::default();
                        return page(shared, id, &q, Shown::said(text::share_ended(&g.label), true)).await;
                    }
                    Err(e) => Shown::said(e.to_string(), false),
                },
            }
        }
        "get" => {
            let grant = active(shared, &c, GrantDirection::Received)?.into_iter().find(|g| g.id == get("grant"));
            match grant {
                None => Shown::said(fetches::StartError::NoShare.to_string(), false),
                Some(g) => match fetches::start_for_person(shared, &g, &get("file"))? {
                    Ok(_) => Shown { live: true, ..Default::default() },
                    Err(e) => Shown { live: true, ..Shown::said(e.to_string(), false) },
                },
            }
        }
        "share" => {
            let until = match get("until").as_str() {
                "90" => Until::Days(90),
                "7" => Until::Days(7),
                "none" => Until::NoEnd,
                _ => Until::Days(30),
            };
            let req = CreateGrant {
                // Shared as the person, as the guided share does when no agent is picked.
                agent: Some(PERSON.to_owned()),
                contact: c.device_id.clone(),
                // Left out where the contact shows no agent. What names none is refused by `create`.
                to_agent: Some(get("to")).filter(|t| !t.is_empty()).unwrap_or_else(|| ALL_AGENTS.into()),
                label: super::share::fitting_label(get("label")),
                folder: get("pick"),
                exceptions: vec![],
                until,
                ask_in_return: false,
            };
            match grants::create(shared, req)? {
                Ok(created) => {
                    let mut q = FoldersQuery::open(Some(format!("mine:{}", created.grant.id)));
                    q.mode = q_back(&get("back")).map(str::to_owned);
                    return page(shared, id, &q, Shown::said(text::shared_folder(&c.display_name()), true)).await;
                }
                Err(e) => Shown { note: Some((e.to_string(), false)), typed: f.clone(), ..Default::default() },
            }
        }
        "ask" => {
            let words = get("note");
            if words.is_empty() {
                Shown { note: Some((text::NOTE_EMPTY.to_owned(), false)), typed: f.clone(), ..Default::default() }
            } else {
                match messages::ask_folder_as_person(shared, &c, &words)? {
                    Ok(_) => {
                        let q = FoldersQuery::default();
                        return page(shared, id, &q, Shown::said(text::folder_asked(&c.display_name()), true)).await;
                    }
                    Err(e) => Shown {
                        note: Some((format!("{} {e}", text::NOTE_NOT_SENT), false)),
                        typed: f.clone(),
                        ..Default::default()
                    },
                }
            }
        }
        "reveal" => {
            let seq = get("seq").parse::<i64>().unwrap_or_default();
            let fetch =
                shared.store.fetch_by_seq(seq)?.filter(|x| x.contact == c.device_id && x.state == FetchState::Done);
            let inbox = settings::inbox_dir(&shared.store);
            match fetch.and_then(|x| x.local_path).filter(|p| notes::may_reveal(FsPath::new(p), &inbox)) {
                Some(p) => {
                    notes::reveal(FsPath::new(&p));
                    Shown { live: true, ..Shown::said(text::SHOWN_IN_FOLDER, true) }
                }
                None => Shown::default(),
            }
        }
        _ => Shown::default(),
    };
    // A form that was refused is shown again where it was.
    let mut q = q;
    if !shown.typed.is_empty() && (action == "share" || action == "ask") {
        q.mode = Some(action.to_owned());
    }
    page(shared, id, &q, shown).await
}

/// Where sharing leads back to: the paper clip, or nowhere.
fn q_back(back: &str) -> Option<&'static str> {
    (back == "point").then_some("point")
}

/// The folders a note can point into, and the names two of them have. The other side could
/// fetch from the wrong one of two, so neither is offered.
fn pointable(mine: &[Grant]) -> (Vec<Grant>, Vec<String>) {
    let (one, mut same): (Vec<_>, Vec<_>) =
        mine.iter().cloned().partition(|g| mine.iter().filter(|o| o.label == g.label).count() == 1);
    same.dedup_by(|a, b| a.label == b.label);
    (one, same.into_iter().map(|g| g.label).collect())
}

/// The conversation with the window over it.
pub(super) async fn page(shared: &Arc<Shared>, id: &str, q: &FoldersQuery, shown: Shown) -> anyhow::Result<Page> {
    let Some(c) = contact_of(shared, id)? else {
        return conversation::page(shared, id, Conversation::default());
    };
    let token = shared.token();
    let who = c.display_name();
    // A card led here: the window shows the way back to it, also after a step in it.
    super::chat_about::came_from(shared, &c, q.from.as_deref());
    // Before anything is read: what changes from here on reloads the window.
    let rev = shared.rev();
    let mode = q.mode.as_deref().filter(|m| ["share", "ask", "point"].contains(m));
    let point = mode == Some("point");
    // Only to someone a note can be written to.
    if point && notes::contact_for_notes(shared, id)?.is_none_or(|c| !c.verified) {
        return conversation::page(shared, id, Conversation::default());
    }
    let mut mine = active(shared, &c, GrantDirection::Given)?;
    let mut theirs = active(shared, &c, GrantDirection::Received)?;
    let mut same = vec![];
    if point {
        (mine, same) = pointable(&mine);
        theirs.clear();
    }
    let own = if point { Side::Point } else { Side::Mine };

    // The open folder: the one asked for, else the first there is.
    let chosen =
        q.f.as_deref()
            .and_then(|f| f.split_once(':'))
            .and_then(|(side, gid)| match side {
                "mine" => mine.iter().find(|g| g.id == gid).map(|g| (own, g)),
                "theirs" => theirs.iter().find(|g| g.id == gid).map(|g| (Side::Theirs, g)),
                _ => None,
            })
            .or_else(|| mine.first().map(|g| (own, g)))
            .or_else(|| theirs.first().map(|g| (Side::Theirs, g)));
    let dir = if q.f.is_some() { clean_dir(q.dir.as_deref()) } else { String::new() };
    let chosen = if mode.is_none() || point { chosen } else { None };

    // The left side.
    let row = |side: Side, g: &Grant| -> String {
        let current = chosen.is_some_and(|(s, x)| s == side && x.id == g.id);
        let until = match g.expires_at.as_deref() {
            Some(t) => text::until_day(&date(t)),
            None => text::NO_END_DATE.to_owned(),
        };
        let stop = if side == Side::Mine {
            form(
                &format!("{}/stop", base(&c)),
                token,
                &format!(
                    r#"<input type="hidden" name="grant" value="{gid}"><input type="hidden" name="f" value="{f}"><button class="fm__remove" title="{title}" aria-label="{title}">✕</button>"#,
                    gid = esc(&g.id),
                    f = esc(&chosen.map(|(s, x)| format!("{}:{}", s.key(), x.id)).unwrap_or_default()),
                    title = esc(&text::stop_sharing_named(&g.label)),
                ),
            )
        } else {
            String::new()
        };
        let ask = if shown.ask_stop.as_deref() == Some(g.id.as_str()) {
            format!(
                r#"<div class="fm__ask"><p>{}</p><div class="replies replies--left">{}<a class="pill small" href="{}">{}</a></div></div>"#,
                esc(&text::stop_sharing_ask(&g.label, &who)),
                form(
                    &format!("{}/stop", base(&c)),
                    token,
                    &format!(
                        r#"<input type="hidden" name="grant" value="{}"><input type="hidden" name="step" value="do"><button class="pill pill--primary small">{}</button>"#,
                        esc(&g.id),
                        esc(text::YES_STOP)
                    ),
                ),
                esc(&at(&c, side, g, "")),
                esc(text::NO_KEEP),
            )
        } else {
            String::new()
        };
        format!(
            r#"<li class="fm__folder{cur}"><a href="{href}"{aria}><span class="fm__icon fm__icon--folder" aria-hidden="true"></span><span class="fm__label"><span>{label}</span><small>{until}</small></span></a>{stop}{ask}</li>"#,
            cur = if current { " is-current" } else { "" },
            href = esc(&at(&c, side, g, "")),
            aria = if current { r#" aria-current="true""# } else { "" },
            label = esc(&g.label),
            until = esc(&until),
        )
    };
    let list = |side: Side, gs: &[Grant], none: String| -> String {
        if gs.is_empty() {
            format!(r#"<p class="fm__none">{}</p>"#, esc(&none))
        } else {
            format!(r#"<ul class="fm__folders">{}</ul>"#, gs.iter().map(|g| row(side, g)).collect::<String>())
        }
    };
    let back = esc(if point { "&back=point" } else { back_part(q) });
    let add = |which: &str, label: &str| {
        let current = mode == Some(which);
        format!(
            r#"<a class="fm__add{}" href="{}?mode={which}{back}"{}><span aria-hidden="true">＋</span> {}</a>"#,
            if current { " is-current" } else { "" },
            esc(&base(&c)),
            if current { r#" aria-current="true""# } else { "" },
            esc(label)
        )
    };
    let same: String =
        same.iter().map(|l| format!(r#"<p class="fm__none">{}</p>"#, esc(&text::point_same_name(l)))).collect();
    let their_part = if point {
        String::new()
    } else {
        format!(
            r#"<h3>{}</h3>{}{}"#,
            esc(&text::they_share(&who)),
            list(Side::Theirs, &theirs, text::they_share_none(&who)),
            add("ask", text::ASK_FOR_FOLDER),
        )
    };
    let title = if point { text::point_title(&who) } else { text::folders_title(&who) };
    let side = format!(
        r#"<nav class="fm__side" data-scroll="side" aria-label="{nav}"><h3>{you_share}</h3>{mine}{same}{share}{their_part}</nav>"#,
        nav = esc(&title),
        you_share = esc(text::YOU_SHARE),
        mine = if mine.is_empty() && !same.is_empty() {
            String::new()
        } else {
            list(own, &mine, text::you_share_none(&who))
        },
        share = add("share", text::SHARE_A_FOLDER),
    );

    // The right side.
    let main = match (mode, chosen) {
        (Some("share"), _) => share_pane(shared, &c, q, &shown)?,
        (Some("ask"), _) => ask_pane(shared, &c, &shown),
        (Some(_), None) => format!(
            r#"<div class="fm__empty"><div><p>{}</p><p><a class="pill pill--primary" href="{}?mode=share{back}">{}</a></p></div></div>"#,
            esc(&text::point_intro(&who)),
            esc(&base(&c)),
            esc(text::SHARE_A_FOLDER)
        ),
        (None, None) => format!(r#"<div class="fm__empty"><p>{}</p></div>"#, esc(&text::folders_empty(&who))),
        (_, Some((side, g))) => content(shared, &c, side, g, &dir, q.after.as_deref(), shown.live).await?,
    };

    let note = match &shown.note {
        Some((m, ok)) => {
            format!(r#"<p class="feedback {}" role="status">{}</p>"#, if *ok { "ok" } else { "bad" }, esc(m))
        }
        None => String::new(),
    };
    let window = format!(
        r#"<div class="modal-backdrop"><section class="modal fm" role="dialog" aria-modal="true" aria-labelledby="fm-title"><header class="modal__head"><h2 id="fm-title">{title}</h2><a class="modal__close" href="/contacts/{id}" aria-label="{close}">✕</a></header>{came}{note}<div class="fm__body">{side}<div class="fm__main" data-scroll="main">{main}</div></div></section></div>"#,
        title = esc(&title),
        id = esc(&c.device_id),
        close = esc(text::CLOSE),
        came = super::chat_about::way_back(shared, &c, false),
    );

    let mut p = conversation::page(shared, id, Conversation::default())?;
    p.body.push_str(&window);
    p.url = match (mode, chosen) {
        (Some(m), None) => format!("{}?mode={m}{}", base(&c), if m == "share" { back_part(q) } else { "" }),
        (_, Some((side, g))) => at(&c, side, g, &dir),
        (None, None) => base(&c),
    };
    // A question asked in the window, or a form being filled in, stays until it is answered.
    p.live = (shown.ask_stop.is_none() && (mode.is_none() || point)).then_some(rev);
    Ok(p)
}

/// `back` of the share links, carried along.
fn back_part(q: &FoldersQuery) -> &'static str {
    if q.back.as_deref().and_then(q_back).is_some() { "&back=point" } else { "" }
}

/// Share mode: a folder of this computer, chosen as in a file manager, then how long.
fn share_pane(shared: &Shared, c: &Contact, q: &FoldersQuery, shown: &Shown) -> anyhow::Result<String> {
    let token = shared.token();
    let who = c.display_name();
    let typed = |k: &str| shown.typed.get(k).cloned();
    let protected = grants::Protected::of(shared);
    let refusal = |path: &str| grants::refusal(FsPath::new(path), &protected);
    let picked = typed("pick").or_else(|| q.pick.clone()).filter(|p| FsPath::new(p).is_dir());
    // A folder that cannot be shared gets no form: the chooser opens there and says why.
    let (pick, refused) = match picked {
        Some(p) if refusal(&p).is_some() => (None, Some(p)),
        p => (p, None),
    };
    let back = back_part(q);
    let browse_url = |path: &str| format!("{}?mode=share{back}&browse={}", base(c), notes::urlencode(path));
    let pick_url = |path: &str| format!("{}?mode=share{back}&pick={}", base(c), notes::urlencode(path));
    let title = format!(r#"<h3 class="fm__title">{}</h3>"#, esc(&text::share_with(&who)));

    if let Some(folder) = pick {
        let name = FsPath::new(&folder).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let sum = grants::summarize(FsPath::new(&folder), &[]);
        let label = typed("label").unwrap_or_else(|| super::share::label_from(&name));
        let until = typed("until").unwrap_or_else(|| "30".into());
        // All of the contact's agents, or one it shows this computer.
        let mut agents = work::agents_to_write_to(shared, c)?;
        let to = typed("to").filter(|t| t != ALL_AGENTS && valid_agent_name(t));
        agents.extend(to.clone().filter(|t| !agents.contains(t)));
        let for_whom = if agents.is_empty() {
            String::new()
        } else {
            let option = |value: &str, label: &str, chosen: bool| {
                let chosen = if chosen { " selected" } else { "" };
                format!(r#"<option value="{}"{chosen}>{}</option>"#, esc(value), esc(label))
            };
            let all = option(ALL_AGENTS, &text::share_for_all(&who), to.is_none());
            let each = agents.iter().map(|a| option(a, &text::share_for_one(a), to.as_ref() == Some(a)));
            format!(
                r#"<label for="fm-to">{}</label><select id="fm-to" name="to">{all}{}</select>"#,
                esc(text::SHARE_FOR_WHOM),
                each.collect::<String>()
            )
        };
        let radio = |value: &str, text: &str| {
            format!(
                r#"<label class="radio"><input type="radio" name="until" value="{value}"{}> {}</label>"#,
                if until == value { " checked" } else { "" },
                esc(text)
            )
        };
        let body = format!(
            r#"<input type="hidden" name="pick" value="{pick}"><input type="hidden" name="mode" value="share"><input type="hidden" name="back" value="{back_to}">
<div class="fm__chosen"><span class="fm__icon fm__icon--folder" aria-hidden="true"></span><span class="fm__name">{name}<small>{facts}</small></span><a class="pill small" href="{back}">{other}</a></div>
<label for="fm-label">{name_label}</label><input id="fm-label" name="label" value="{label}" maxlength="32" autocomplete="off" autocapitalize="none" spellcheck="false">
<p class="hint">{name_hint}</p>
{for_whom}
<fieldset><legend>{how_long}</legend><div class="radios">{d7}{d30}{d90}{none}</div></fieldset>
<p class="hint">{can_read}</p>
<div class="replies replies--left"><button class="pill pill--primary">{share}</button><a class="pill" href="/contacts/{id}/share?advanced=1&amp;folder={folder_url}">{more}</a></div>"#,
            pick = esc(&folder),
            name = esc(&name),
            facts = esc(&text::folder_holds(sum.files, sum.more)),
            back_to = esc(q.back.as_deref().and_then(q_back).unwrap_or_default()),
            back = esc(&browse_url(FsPath::new(&folder).parent().and_then(|p| p.to_str()).unwrap_or_default())),
            other = esc(text::OTHER_FOLDER),
            name_label = esc(&text::name_they_see(&who)),
            label = esc(&label),
            name_hint = esc(text::LABEL_RULE),
            how_long = esc(text::FOR_HOW_LONG),
            d7 = radio("7", text::DAYS_7),
            d30 = radio("30", text::DAYS_30),
            d90 = radio("90", text::DAYS_90),
            none = radio("none", text::NO_END_DATE),
            can_read = esc(&text::they_can_read(&who)),
            share = esc(text::SHARE),
            id = esc(&c.device_id),
            folder_url = esc(&notes::urlencode(&folder)),
            more = esc(text::MORE_CHOICES_SHORT),
        );
        return Ok(format!(r#"{title}{}"#, form(&format!("{}/share", base(c)), token, &body)));
    }

    let Some(listing) = grants::list_folder(refused.as_deref().or(q.browse.as_deref()), false) else {
        return Ok(format!(r#"{title}<p class="feedback bad">{}</p>"#, esc(text::FOLDER_NOT_OPENED)));
    };
    let mut rows = String::new();
    if let Some(parent) = &listing.parent {
        rows.push_str(&format!(
            r#"<li class="fm__entry fm__entry--up"><a href="{}"><span class="fm__icon fm__icon--up" aria-hidden="true"></span><span class="fm__name">{}</span></a></li>"#,
            esc(&browse_url(parent)),
            esc(text::POINT_UP)
        ));
    }
    for name in &listing.folders {
        let path = FsPath::new(&listing.path).join(name);
        let path = path.to_string_lossy();
        let choose = match refusal(&path) {
            Some(_) => String::new(),
            None => format!(
                r#"<div class="fm__act"><a class="pill small" href="{}">{}</a></div>"#,
                esc(&pick_url(&path)),
                esc(text::CHOOSE)
            ),
        };
        rows.push_str(&format!(
            r#"<li class="fm__entry"><a href="{}"><span class="fm__icon fm__icon--folder" aria-hidden="true"></span><span class="fm__name">{}</span></a>{choose}</li>"#,
            esc(&browse_url(&path)),
            esc(name),
        ));
    }
    if listing.folders.is_empty() {
        rows.push_str(&format!(r#"<li class="fm__entry fm__entry--none">{}</li>"#, esc(text::NO_FOLDERS_HERE)));
    }
    // The button, or in its place why there is none. After a refused form the window says it.
    let (button, why) = match refusal(&listing.path) {
        None => (
            format!(
                r#"<a class="pill pill--primary small" href="{}">{}</a>"#,
                esc(&pick_url(&listing.path)),
                esc(text::SHARE_THIS_FOLDER)
            ),
            String::new(),
        ),
        Some(_) if shown.note.is_some() => Default::default(),
        Some(why) => (String::new(), format!(r#"<p class="hint">{}</p>"#, esc(why))),
    };
    let here =
        format!(r#"<div class="fm__here"><span class="fm__where">{}</span>{button}</div>{why}"#, esc(&listing.path));
    Ok(format!(
        r#"{title}<p class="fm__intro">{}</p>{here}<ul class="fm__entries">{rows}</ul>"#,
        esc(text::CHOOSE_FOLDER_HINT)
    ))
}

/// Ask mode: a note to the contact, as the person. Another person is asked with words;
/// an ask for a folder travels only between agents.
fn ask_pane(shared: &Shared, c: &Contact, shown: &Shown) -> String {
    let who = c.display_name();
    let title = format!(r#"<h3 class="fm__title">{}</h3>"#, esc(&text::ask_for_folder_title(&who)));
    if !c.verified {
        return format!(
            r#"{title}<p>{} <a href="/contacts/{}/sheet#verify">{}</a></p>"#,
            esc(&text::note_needs_pin(&who)),
            esc(&c.device_id),
            esc(text::CHECK_WITH_PIN)
        );
    }
    if shared.lacks_person(&c.device_id) {
        return format!(r#"{title}<p>{}</p>"#, esc(&text::notes_need_update(&who)));
    }
    let words = shown.typed.get("note").cloned().unwrap_or_else(|| text::ASK_FOLDER_WORDS.to_owned());
    let body = format!(
        r#"<input type="hidden" name="mode" value="ask"><label for="fm-note">{label}</label><textarea id="fm-note" name="note" rows="4" maxlength="{max}">{words}</textarea>
<p class="hint">{hint}</p><div class="replies replies--left"><button class="pill pill--primary">{send}</button></div>"#,
        label = esc(&text::write_note(&who)),
        max = messages::MAX_TEXT,
        words = esc(&words),
        hint = esc(&text::ask_folder_hint(&who)),
        send = esc(text::NOTE_SEND),
    );
    format!("{title}{}", form(&format!("{}/ask", base(c)), shared.token(), &body))
}

/// The path above, as links: the folder's name, then each folder down to `dir`.
fn crumbs(c: &Contact, side: Side, g: &Grant, dir: &str) -> String {
    let segs: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    let mut out = format!(r#"<a href="{}">{}</a>"#, esc(&at(c, side, g, "")), esc(&g.label));
    for i in 0..segs.len() {
        let path = segs[..=i].join("/");
        if i + 1 == segs.len() {
            out.push_str(&format!(
                r#"<span aria-hidden="true">/</span><span aria-current="page">{}</span>"#,
                esc(segs[i])
            ));
        } else {
            out.push_str(&format!(
                r#"<span aria-hidden="true">/</span><a href="{}">{}</a>"#,
                esc(&at(c, side, g, &path)),
                esc(segs[i])
            ));
        }
    }
    format!(r#"<nav class="fm__crumbs" aria-label="{}">{out}</nav>"#, esc(text::WHERE_IN_FOLDER))
}

pub(super) fn day_of(modified: Option<&str>) -> String {
    modified.map(date).unwrap_or_default()
}

/// The right side for the open folder.
async fn content(
    shared: &Arc<Shared>,
    c: &Contact,
    side: Side,
    g: &Grant,
    dir: &str,
    after: Option<&str>,
    live: bool,
) -> anyhow::Result<String> {
    let token = shared.token();
    let who = c.display_name();
    let segs: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    let path_of = |name: &str| if dir.is_empty() { name.to_owned() } else { format!("{dir}/{name}") };

    let (intro, entries, more, problem) = match side {
        Side::Mine | Side::Point => {
            let rules = serve::Rules::new(g.exceptions.as_deref().unwrap_or_default());
            let found =
                g.path.as_deref().and_then(|root| serve::resolve(FsPath::new(root), dir, &rules, serve::Want::Dir));
            let intro = if side == Side::Point { text::point_intro(&who) } else { text::fm_they_see(&who) };
            match found {
                Some(serve::Found::Dir(d)) => {
                    let (entries, more) = serve::page(&d, &segs, &rules, None, usize::MAX);
                    (intro, entries, more.then(String::new), None)
                }
                _ => (intro, vec![], None, Some(text::FOLDER_GONE.to_owned())),
            }
        }
        Side::Theirs => {
            let intro = text::fm_their_folder(&who);
            match list_theirs(shared, c, g, dir, after, live).await? {
                Ok((entries, next)) => (intro, entries, next, None),
                Err(why) => (intro, vec![], None, Some(why)),
            }
        }
    };

    // Folders first, then files, each by name as a person reads it.
    let mut entries = entries;
    entries.sort_by_cached_key(|e| (e.kind != EntryKind::Dir, e.name.to_lowercase()));

    // The newest fetch of each file of this folder, for its state.
    let fetched: HashMap<String, Fetch> = if side == Side::Theirs {
        let mut map = HashMap::new();
        for f in shared.store.fetches(Some(&c.device_id), 500)?.into_iter().filter(|f| f.grant_id == g.id) {
            let newer = map.get(&f.path).is_none_or(|o: &Fetch| o.seq < f.seq);
            if newer {
                map.insert(f.path.clone(), f);
            }
        }
        map
    } else {
        HashMap::new()
    };

    let mut rows = String::new();
    if !segs.is_empty() {
        let up = segs[..segs.len() - 1].join("/");
        rows.push_str(&format!(
            r#"<li class="fm__entry fm__entry--up"><a href="{}"><span class="fm__icon fm__icon--up" aria-hidden="true"></span><span class="fm__name">{}</span></a></li>"#,
            esc(&at(c, side, g, &up)),
            esc(text::POINT_UP)
        ));
    }
    for e in &entries {
        rows.push_str(&entry_row(c, token, side, g, e, &path_of(&e.name), fetched.get(&path_of(&e.name)), &who));
    }
    if entries.is_empty() && problem.is_none() {
        rows.push_str(&format!(r#"<li class="fm__entry fm__entry--none">{}</li>"#, esc(text::POINT_EMPTY)));
    }
    let more = match more {
        Some(next) if side == Side::Theirs && !next.is_empty() => format!(
            r#"<p class="fm__more"><a class="pill small" href="{}&amp;after={}">{}</a></p>"#,
            esc(&at(c, side, g, dir)),
            esc(&notes::urlencode(&next)),
            esc(text::SHOW_MORE)
        ),
        Some(_) => format!(r#"<p class="fm__more quiet">{}</p>"#, esc(text::FOLDER_TOO_LONG)),
        None => String::new(),
    };
    let problem = problem.map(|p| format!(r#"<p class="feedback bad">{}</p>"#, esc(&p))).unwrap_or_default();
    let asks = if side == Side::Theirs && g.asks_first {
        format!(r#"<p class="quiet">{}</p>"#, esc(&text::needs_ok(&who)))
    } else {
        String::new()
    };
    Ok(format!(
        r#"{crumbs}<p class="fm__intro">{intro}</p>{asks}{problem}<ul class="fm__entries">{rows}</ul>{more}"#,
        crumbs = crumbs(c, side, g, dir),
        intro = esc(&intro),
    ))
}

#[allow(clippy::too_many_arguments)]
fn entry_row(
    c: &Contact,
    token: &str,
    side: Side,
    g: &Grant,
    e: &Entry,
    path: &str,
    fetch: Option<&Fetch>,
    who: &str,
) -> String {
    if e.kind == EntryKind::Dir {
        return format!(
            r#"<li class="fm__entry"><a href="{}"><span class="fm__icon fm__icon--folder" aria-hidden="true"></span><span class="fm__name">{}</span></a></li>"#,
            esc(&at(c, side, g, path)),
            esc(&e.name)
        );
    }
    let mut facts = vec![text::bytes(e.size.unwrap_or_default())];
    let day = day_of(e.modified.as_deref());
    if !day.is_empty() {
        facts.push(day);
    }
    if e.ask {
        facts.push(if side == Side::Theirs { text::fm_asked_first(who) } else { text::POINT_ASKS.to_owned() });
    }
    let action = match side {
        Side::Mine => String::new(),
        Side::Point => format!(
            r##"<div class="fm__act"><a class="pill small" href="/contacts/{}?attach={}#note">{}</a></div>"##,
            esc(&c.device_id),
            esc(&notes::urlencode(&format!("{}/{path}", g.label))),
            esc(text::CHOOSE)
        ),
        Side::Theirs => fetch_state(c, token, g, path, fetch, who),
    };
    format!(
        r#"<li class="fm__entry"><div class="fm__file"><span class="fm__icon fm__icon--file" aria-hidden="true"></span><span class="fm__name">{name}<small>{facts}</small></span></div>{action}</li>"#,
        name = esc(&e.name),
        facts = esc(&facts.join(" · ")),
    )
}

/// "Get", or what became of it.
fn fetch_state(c: &Contact, token: &str, g: &Grant, path: &str, fetch: Option<&Fetch>, who: &str) -> String {
    let get = |label: &str| {
        form(
            &format!("{}/get", base(c)),
            token,
            &format!(
                r#"<input type="hidden" name="grant" value="{}"><input type="hidden" name="file" value="{}"><input type="hidden" name="f" value="theirs:{}"><input type="hidden" name="dir" value="{}"><button class="pill small">{}</button>"#,
                esc(&g.id),
                esc(path),
                esc(&g.id),
                esc(path.rsplit_once('/').map(|(d, _)| d).unwrap_or_default()),
                esc(label)
            ),
        )
    };
    match fetch {
        None => format!(r#"<div class="fm__act">{}</div>"#, get(text::GET)),
        Some(f) if f.state == FetchState::Done => format!(
            r#"<div class="fm__act"><span class="fm__state fm__state--done">{}</span>{}</div>"#,
            esc(text::FETCHED_HERE),
            form(
                &format!("{}/reveal", base(c)),
                token,
                &format!(
                    r#"<input type="hidden" name="seq" value="{}"><input type="hidden" name="f" value="theirs:{}"><input type="hidden" name="dir" value="{}"><button class="pill small">{}</button>"#,
                    f.seq,
                    esc(&g.id),
                    esc(path.rsplit_once('/').map(|(d, _)| d).unwrap_or_default()),
                    esc(text::SHOW_IN_FOLDER)
                ),
            )
        ),
        Some(f) if f.state == FetchState::Working && f.tries == 0 => {
            format!(r#"<div class="fm__act"><span class="fm__state">{}</span></div>"#, esc(text::GETTING))
        }
        Some(f) if f.state == FetchState::Working => format!(
            r#"<div class="fm__act"><span class="fm__state">{}</span></div>"#,
            esc(&fetches::reason(f, who).unwrap_or_else(|| text::GETTING.to_owned()))
        ),
        Some(f) => format!(
            r#"<div class="fm__act"><span class="fm__state fm__state--bad">{}</span>{}</div>"#,
            esc(&fetches::reason(f, who).unwrap_or_default()),
            get(text::TRY_AGAIN)
        ),
    }
}

/// Pages of the contacts' folders as they were listed last. When the script reloads the open
/// window, or "Get" shows it again, they are used for a moment instead of asking the contact
/// once more: each listing is a line in the contact's activity, which reloads their window.
#[derive(Default)]
pub struct Listed(Mutex<HashMap<String, (Instant, ListedPage)>>);

type ListedPage = (Vec<Entry>, Option<String>);

impl Listed {
    fn get(&self, key: &str) -> Option<ListedPage> {
        self.0.lock().unwrap().get(key).filter(|(at, _)| at.elapsed() < LISTED_FOR).map(|(_, p)| p.clone())
    }

    fn put(&self, key: String, page: ListedPage) {
        let mut pages = self.0.lock().unwrap();
        pages.retain(|_, (at, _)| at.elapsed() < LISTED_FOR);
        pages.insert(key, (Instant::now(), page));
    }
}

/// One page of a folder the contact shares, from the contact's computer.
pub(super) async fn list_theirs(
    shared: &Shared,
    c: &Contact,
    g: &Grant,
    dir: &str,
    after: Option<&str>,
    live: bool,
) -> anyhow::Result<Result<ListedPage, String>> {
    let who = c.display_name();
    let Some(device) = parse_device_id(&c.device_id) else { return Ok(Err(text::not_reachable(&who))) };
    let agent = fetches::local_agent(shared, g)?;
    let t = Target { contact: device, from: &agent, to: &g.peer_agent, grant: &g.id, deadline: None };
    let after = after.filter(|a| crate::proto::path::valid_segment(a));
    let key = format!("{}\n{}\n{dir}\n{}", c.device_id, g.id, after.unwrap_or_default());
    if live && let Some(page) = shared.listed.get(&key) {
        return Ok(Ok(page));
    }
    Ok(match tokio::time::timeout(LIST_WAIT, documents::list(shared, &t, dir, after)).await {
        Ok(Ok(page)) => {
            let page = (page.entries, page.next);
            shared.listed.put(key, page.clone());
            Ok(page)
        }
        Ok(Err(DocError::NeedsUpdate)) => Err(text::needs_update(&who)),
        Ok(Err(DocError::NotListed)) => Err(text::NOT_LISTED.into()),
        Ok(Err(DocError::AgentHidden)) => Err(text::AGENT_HIDDEN.into()),
        Ok(Err(DocError::Peer(PeerError::Rejected(e)))) => Err(text::fetch_reason(e.code.as_str(), &who)),
        Ok(Err(e)) => {
            tracing::debug!("folder window list: {e}");
            Err(text::not_reachable(&who))
        }
        Err(_) => Err(text::not_reachable(&who)),
    })
}
