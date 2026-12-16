//! "Ask Klopf about Ben": the private questions beside a contact's conversation
//! (CHAT-SPEC, C7).
//!
//! Under a conversation stand two fields, and one of them shows at a time. "Write to Ben"
//! is the note field as before: what is typed there is a note for Ben or an agent Ben
//! shows, and nothing else. "Ask Klopf about Ben" is a form of its own, with its own
//! address, its own field and its own button: what is typed there is read by the rules of
//! "Ask Klopf" with Ben as what it is about ([`chat::about`]), and goes to nobody. The
//! person chooses which of the two shows; no word, no message that arrives and no update
//! of the page does. Nothing typed in one field is ever put into the other: the two are
//! different fields of different forms, and the page fills neither from what was asked.
//!
//! The questions and the cards are kept for each contact by itself, as long as Klopf
//! runs, and nowhere else: they are no notes, and no part of the messages, the previews,
//! the records or an export. The contact a question is about comes from the address of
//! the page, so two windows on two contacts cannot mix them, and a reload asks nothing
//! again.
//!
//! The cards are those of "Ask Klopf", made for this contact. Nothing is made here, and no
//! AI program reads here: a tool, an agent of one's own and "Understand with …" are in
//! "Ask Klopf", and the card names the way there. Another contact named in the words
//! changes nothing: the card names the way to their conversation, and the question does
//! not go along.
//!
//! A full view opened from a card (the folders window, the contact's sheet, the page to
//! work on their computer) shows the way back to the card until the person is back.

use std::{collections::HashMap, sync::Arc};

use axum::{
    Form,
    extract::{Path, State},
    response::Response,
};

use super::{
    chat_agents, chat_guide,
    chat_ui::{self, At, Kind, card, wishes_at},
    conversation::{self, View, klopf_bubble, waiting_count},
    html::esc,
    sheet::day,
    side::{self, KLOPF_ICON},
    text,
    ui::{Fields, render, stale, token_ok},
};
use crate::{
    daemon::{
        Shared,
        chat::{self, Intent, Reason, Said, Step, Talk, Turn, Which, understand},
        fetches,
    },
    store::{Contact, ContactState},
};

/// What the shortcuts of the private part show: each about this contact.
const SHORTCUTS: [Intent; 5] = [Intent::Files, Intent::Access, Intent::Use, Intent::Pending, Intent::Tool];

fn action(c: &Contact) -> String {
    format!("/contacts/{}/klopf", c.device_id)
}

/// The address of the conversation with the private part open.
fn asking(c: &Contact) -> String {
    format!("/contacts/{}?klopf=1", c.device_id)
}

fn at<'a>(talk: &'a Talk, c: &Contact) -> At<'a> {
    At { talk, action: action(c), from: "klopf", again: format!("{}#last", asking(c)) }
}

fn contact(shared: &Shared, id: &str) -> anyhow::Result<Option<Contact>> {
    Ok(shared.store.contact(id)?.filter(|c| c.state == ContactState::Accepted))
}

/// What the form said, as far as it can be said here: typed words, a shortcut, a button of
/// a folder. Buttons that make something or start a program are none here.
fn said(f: &HashMap<String, String>) -> Option<Said> {
    match chat_ui::said(f)? {
        Said::Understand(_) | Said::Make(_) | Said::Agent(_) => None,
        said => Some(said),
    }
}

/// `POST /contacts/{id}/klopf`: a question about this contact, or a button of a card here.
/// It is kept as a turn beside this contact's conversation and answered by the page. Two
/// buttons do more than that, as in "Ask Klopf": `open` asks the contact's computer for
/// the folder's list, and `get` starts a fetch.
pub(super) async fn ask_post(State(shared): State<Arc<Shared>>, Path(id): Path<String>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let page = async {
        if let Some(c) = contact(&shared, &id)?
            && let Some(said) = said(&f)
        {
            take(&shared, &c, said).await?;
        }
        conversation::page(&shared, &id, View { ask: true, ..Default::default() })
    };
    render(&shared, page.await)
}

async fn take(shared: &Arc<Shared>, c: &Contact, said: Said) -> anyhow::Result<()> {
    let talk = shared.asides.of(&c.device_id);
    let known = understand::known(shared)?;
    let step = talk.say_about(said.clone(), &known, &c.device_id);
    // "Do it", only for this contact: a button of a card about someone else does nothing.
    if let Said::Run { who, .. } = &said {
        if *who == c.device_id {
            super::chat_use::run(shared, &talk, &said)?;
        }
        return Ok(());
    }
    if let Said::MarkRead(marks) = &said {
        return chat_guide::mark(shared, &talk, marks);
    }
    if let Said::AppFor { .. } = &said {
        return super::chat_apps::save(shared, &talk, &said);
    }
    let Step::Folder(place) = &step else { return Ok(()) };
    match &said {
        Said::Open(_) => chat_ui::list(shared, &talk, place).await?,
        // The list Klopf holds stays as it is: "Get" asks for no list.
        Said::Get(_, file) => {
            if let Some((_, g)) = chat_ui::share(shared, place)?
                && let Err(e) = fetches::start_for_person(shared, &g, &chat_ui::path_in(&place.dir, file))?
            {
                talk.note(e.to_string());
            }
        }
        _ => {}
    }
    Ok(())
}

/// `POST /contacts/{id}/klopf/clear`: the questions beside this conversation are forgotten.
/// Notes, drafts, decisions and records are not part of them and stay.
pub(super) async fn clear_post(State(shared): State<Arc<Shared>>, Path(id): Path<String>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    shared.asides.forget(&id);
    render(&shared, conversation::page(&shared, &id, View { ask: true, ..Default::default() }))
}

/// The place on the page a turn leads to: the last question, once there is one.
pub(super) fn place(shared: &Shared, c: &Contact) -> &'static str {
    match shared.asides.held(&c.device_id) {
        Some(talk) if !talk.turns().is_empty() => "#last",
        _ => "#klopf",
    }
}

/// A button that leads to "Ask Klopf" and says so: the card there is for this contact.
fn in_klopf(shared: &Shared, intent: Intent, who: Option<&Contact>, says: &str) -> String {
    let who =
        who.map(|c| format!(r#"<input type="hidden" name="who" value="{}">"#, esc(&c.device_id))).unwrap_or_default();
    format!(
        r#"<form method="post" action="/chat" class="shortcuts"><input type="hidden" name="token" value="{}">{who}<button class="pill pill--primary" name="do" value="{}">{}</button></form>"#,
        esc(shared.token()),
        intent.key(),
        esc(says)
    )
}

fn open_klopf() -> String {
    format!(r#"<a class="pill" href="/">{}</a>"#, esc(text::CHAT_ABOUT_OPEN_KLOPF))
}

/// Other contacts were named: the way to each of their conversations, by name.
fn elsewhere(c: &Contact, all: &[Contact], ids: &[String]) -> String {
    let others: Vec<&Contact> = ids.iter().filter_map(|id| all.iter().find(|o| o.device_id == *id)).collect();
    let mut names: Vec<String> = others.iter().map(|o| o.display_name()).collect();
    names.dedup();
    let links: String = others
        .iter()
        .map(|o| {
            format!(
                r#"<a class="pill" href="{}#klopf"><span>{} {}</span></a>"#,
                esc(&asking(o)),
                esc(text::CHAT_ABOUT_GO_ASK),
                chat_ui::who_html(o, all)
            )
        })
        .collect();
    card(
        Kind::Nothing,
        &esc(&text::chat_about_named(&names.join(", "))),
        &[&text::chat_about_stays(&c.display_name()), text::CHAT_ABOUT_NOT_ALONG],
        &format!(r#"<div class="replies replies--left">{links}{}</div>"#, open_klopf()),
    )
}

/// The link to what waits in the conversation above, with the private part still open.
fn to_waiting(c: &Contact) -> String {
    format!(
        r##"<div class="replies replies--left"><a class="pill" href="{}#waiting">{}</a></div>"##,
        esc(&asking(c)),
        esc(text::CHAT_ABOUT_TO_WAITING)
    )
}

/// What waits for the person's decision in this conversation. The decision stays above,
/// with its own buttons.
fn pending(shared: &Shared, c: &Contact) -> anyhow::Result<String> {
    let name = c.display_name();
    let title = esc(&text::chat_about_pending_title(&name));
    let elsewhere = format!(
        r#"<p class="quiet">{}</p><div class="replies replies--left">{}</div>"#,
        esc(text::CHAT_ABOUT_WAITS_ELSEWHERE),
        open_klopf()
    );
    let n = waiting_count(shared, c)?;
    if n == 0 {
        return Ok(card(Kind::Shows, &title, &[&text::chat_about_nothing_waits(&name)], &elsewhere));
    }
    let proposals: String = crate::daemon::tasks::waiting(shared)?
        .iter()
        .filter(|w| w.proposal.contact == c.device_id)
        .map(|w| format!(r#"<li><bdi>{}</bdi></li>"#, esc(w.heading().trim_end_matches(':'))))
        .collect();
    let list = if proposals.is_empty() { String::new() } else { format!(r#"<ul class="examples">{proposals}</ul>"#) };
    Ok(card(
        Kind::Shows,
        &title,
        &[&text::klopf_waits_in(&name, n), text::CHAT_PENDING_HINT],
        &format!("{list}{}{elsewhere}", to_waiting(c)),
    ))
}

/// Why Klopf does nothing with the words, and `way`, where what they order is done. No
/// program is offered to read them here.
fn nothing(shared: &Shared, at: &At, c: &Contact, reason: Reason, way: &str) -> anyhow::Result<String> {
    let (what, next) = chat_ui::reason_words(reason);
    // "Approve" and "yes" decide nothing. Where a decision waits, the card says where.
    let waits = if reason == Reason::Decides && waiting_count(shared, c)? > 0 {
        format!(r#"<div class="understand"><p>{}</p>{}</div>"#, esc(text::CHAT_DECIDES_WAITING), to_waiting(c))
    } else {
        String::new()
    };
    Ok(card(
        Kind::Nothing,
        &esc(what),
        &[],
        &format!(
            r#"<p>{}</p><p class="quiet">{}</p>{}{way}{waits}<p class="quiet">{}</p><div class="replies replies--left">{}</div>"#,
            esc(text::CHAT_NOTHING_HAPPENED),
            esc(next),
            wishes_at(&at.action, shared.token(), &SHORTCUTS, None),
            esc(text::CHAT_ABOUT_NO_PROGRAM),
            open_klopf()
        ),
    ))
}

/// What Klopf shows for the last turn, from what this computer holds now, about this
/// contact.
fn answer(shared: &Shared, at: &At, c: &Contact, all: &[Contact], turn: &Turn) -> anyhow::Result<String> {
    let (token, name) = (shared.token(), c.display_name());
    let here = |intents: &[Intent]| wishes_at(&at.action, token, intents, None);
    Ok(match &turn.step {
        Step::Elsewhere(ids) => elsewhere(c, all, ids),
        Step::NotUnderstood(reason) => {
            let way = chat_guide::way_of_order(shared, at, turn, Some(&c.device_id), all)?;
            nothing(shared, at, c, *reason, &way)?
        }
        Step::Guide(page, who) => chat_guide::way(at, *page, who.as_deref(), all),
        Step::Show(Intent::Unread, _) => chat_guide::unread(shared, at, all)?,
        Step::Show(Intent::MyAgents, _) => chat_agents::mine(shared, at, all)?,
        Step::Show(Intent::Apps, _) => super::chat_apps::apps(shared, at, all, Some(c))?,
        Step::Help => {
            let examples: String =
                text::chat_about_examples(&name).iter().map(|e| format!("<li>{}</li>", esc(e))).collect();
            card(
                Kind::Shows,
                &esc(text::CHAT_HELP_TITLE),
                &[&text::chat_about_help(&name)],
                &format!(
                    r#"<ul class="examples">{examples}</ul><p class="quiet">{}</p>{}"#,
                    esc(text::CHAT_HELP_OR),
                    here(&SHORTCUTS)
                ),
            )
        }
        Step::Several(intents, _) => {
            let both = intents.contains(&Intent::Agent) && intents.contains(&Intent::Tool);
            let line = if both { text::CHAT_TOOL_OR_AGENT } else { text::CHAT_SEVERAL_WISHES };
            card(Kind::Asks, &esc(text::CHAT_WHICH_WISH), &[line], &here(intents))
        }
        // A name nobody has: said, and what is offered is about this contact.
        Step::Choose(intent, which, _) => {
            let title = match which {
                Which::Nobody(typed) | Which::Similar(typed) => text::chat_nobody_called(typed),
                Which::SameName(_) | Which::Several => text::chat_about_only(&name),
            };
            card(Kind::Asks, &esc(&title), &[&text::chat_about_only(&name)], &here(&[*intent]))
        }
        Step::Folder(place) => chat_ui::folder(shared, at, place, all)?,
        Step::File(place, file) => chat_ui::file(shared, at, place, file, all)?,
        Step::WhichFile(place, names) => chat_ui::which_file(shared, at, place, names, all)?,
        Step::Show(Intent::Pending, _) => pending(shared, c)?,
        // A tool is made in "Ask Klopf", one at a time: the button says where it leads.
        Step::Show(Intent::Tool, _) => {
            let title = esc(&text::chat_about_tool_title(&name));
            match chat_ui::no_tool(shared, c)? {
                Some(why) => card(Kind::Nothing, &title, &[], &format!(r#"<p class="quiet">{why}</p>"#)),
                None => card(
                    Kind::Shows,
                    &title,
                    &[&text::chat_about_tool(&name)],
                    &in_klopf(shared, Intent::Tool, Some(c), &text::chat_about_make_tool(&name)),
                ),
            }
        }
        Step::Show(Intent::Agent, _) => card(
            Kind::Shows,
            &esc(text::CHAT_ABOUT_AGENT_TITLE),
            &[&text::chat_about_agent(&name)],
            &in_klopf(shared, Intent::Agent, None, text::CHAT_ABOUT_MAKE_AGENT),
        ),
        // Who this is. The conversation is the page one is on: the card leads to the sheet.
        Step::Show(Intent::Contacts, _) => {
            let mut says = vec![text::linked_on(&day(c.verified_at.as_deref().unwrap_or(&c.created_at)), c.verified)];
            if let Some(r) = side::rows(shared)?.iter().find(|r| r.contact.device_id == c.device_id) {
                says.push(chat_ui::reach_words(r));
            }
            card(
                Kind::Shows,
                &chat_ui::who_html(c, all),
                &[&says.join(" · "), text::CHAT_REACHED_HINT],
                &format!(
                    r#"<div class="replies replies--left"><a class="pill pill--primary" href="{}">{}</a></div>"#,
                    esc(&at.larger(&format!("/contacts/{}/sheet", c.device_id))),
                    esc(&text::what_may_do(&name))
                ),
            )
        }
        Step::Show(intent, _) => chat_ui::about(shared, at, *intent, c, all)?,
        // The steps of something in the making and of a program that reads do not come
        // about here.
        _ => nothing(shared, at, c, Reason::Unknown, "")?,
    })
}

/// The private part under a contact's conversation: what it is, the questions so far with
/// the answer to the last of them in full, and the field with its own button.
fn panel(shared: &Shared, c: &Contact) -> anyhow::Result<String> {
    let (token, name) = (shared.token(), c.display_name());
    let all = chat_ui::contacts(shared)?;
    let held = shared.asides.held(&c.device_id);
    let none = Talk::default();
    let talk: &Talk = held.as_deref().unwrap_or(&none);
    let at = at(talk, c);
    let turns = talk.turns();

    // What this part is, in full while nothing is asked yet; after that the heading and the
    // line under the field say it.
    let mut stream = String::new();
    if turns.is_empty() {
        stream.push_str(&klopf_bubble(
            &format!(
                r#"<p>{}</p><p class="quiet">{}</p>"#,
                esc(&text::chat_about_private(&name)),
                esc(&text::chat_about_words(&name))
            ),
            " bubble--wide",
        ));
        stream.push_str(&card(
            Kind::Welcome,
            &esc(&text::chat_about_question(&name)),
            &[],
            &wishes_at(&at.action, token, &SHORTCUTS, None),
        ));
    }
    if let Some(last) = turns.last() {
        stream.push_str(&chat_ui::stream(shared, &at, &turns, &answer(shared, &at, c, &all, last)?));
    }

    let mut foot = format!(
        r#"<form method="post" action="{action}" class="askbox__row"><input type="hidden" name="token" value="{token}"><label class="visually-hidden" for="aside-text">{field}</label><input class="askbox__text" id="aside-text" name="q" maxlength="{max}" placeholder="{placeholder}" autocomplete="off" enterkeyhint="go"><button class="pill pill--primary">{ask}</button></form><p class="askbox__hint">{hint}</p>"#,
        action = esc(&at.action),
        token = esc(token),
        field = esc(&text::chat_about_field(&name)),
        max = chat::MAX_WORDS,
        placeholder = esc(&text::chat_about_placeholder(&name)),
        ask = esc(text::CHAT_ABOUT_ASK),
        hint = esc(&text::chat_about_hint(&name)),
    );
    if !turns.is_empty() {
        foot.push_str(&format!(
            r#"<details class="askbox__more" id="aside-more"><summary>{more}</summary>{shortcuts}</details><form method="post" action="{action}/clear" class="askbox__clear"><input type="hidden" name="token" value="{token}"><button class="linklike">{clear}</button></form>"#,
            more = esc(text::CHAT_ABOUT_SHORTCUTS),
            shortcuts = wishes_at(&at.action, token, &SHORTCUTS, None),
            action = esc(&at.action),
            token = esc(token),
            clear = esc(text::CHAT_ABOUT_CLEAR),
        ));
    }
    foot.push_str(&format!(r#"<p class="aside__all"><a href="/">{}</a></p>"#, esc(text::CHAT_ABOUT_ALL)));

    Ok(format!(
        r#"<section class="aside" id="klopf" aria-labelledby="aside-title"><header class="aside__head">{KLOPF_ICON}<div><h2 class="aside__title" id="aside-title">{title} {who}</h2><p class="aside__sub">{sub}</p></div></header><div class="stream aside__stream">{stream}</div><div class="askbox">{foot}</div></section>"#,
        title = esc(text::CHAT_ABOUT_TITLE),
        who = chat_ui::who_html(c, &all),
        sub = esc(&text::chat_about_sub(&name)),
    ))
}

/// The two fields under a contact's conversation, one showing at a time: the note field
/// (`field`, as [`super::notes::field`] made it) and the private part. Which one shows is
/// the person's choice: two radio buttons, which work without the script and move no text.
/// `ask`: the private part shows, because the person asked there or the address says so.
pub(super) fn modes(shared: &Shared, c: &Contact, ask: bool, field: &str) -> anyhow::Result<String> {
    let name = c.display_name();
    let checked = |on: bool| if on { " checked" } else { "" };
    let write = if field.is_empty() {
        format!(r#"<p class="note-foot quiet">{}</p>"#, esc(&text::chat_about_locked(&name)))
    } else {
        field.to_owned()
    };
    if ask {
        // The person is back at the questions: a full view opened from them is closed.
        if let Some(talk) = shared.asides.held(&c.device_id) {
            talk.came_back();
        }
    }
    Ok(format!(
        r#"<div class="modes" role="group" aria-label="{group}"><input class="modes__radio" type="radio" name="mode" id="mode-write" value=""{w}><label class="modes__tab" for="mode-write">{tab_write}</label><input class="modes__radio" type="radio" name="mode" id="mode-klopf" value="klopf"{a}><label class="modes__tab" for="mode-klopf">{tab_ask}</label><div class="modes__pane modes__pane--write">{write}</div><div class="modes__pane modes__pane--klopf">{panel}</div></div>"#,
        group = esc(text::CHAT_ABOUT_MODES),
        w = checked(!ask),
        a = checked(ask),
        tab_write = esc(&text::chat_about_tab_write(&name)),
        tab_ask = esc(&text::chat_about_tab_ask(&name)),
        panel = panel(shared, c)?,
    ))
}

/// Where the person comes from, in the address of a full view: `chat` or `klopf`.
#[derive(serde::Deserialize, Default)]
pub(super) struct Came {
    from: Option<String>,
}

impl Came {
    /// Keeps where the person comes from, for the contact with this device ID.
    pub(super) fn keep(&self, shared: &Shared, id: &str) {
        if let (Some(from), Ok(Some(c))) = (&self.from, contact(shared, id)) {
            came_from(shared, &c, Some(from));
        }
    }
}

/// A full view of this contact was asked for with `from` in its address: the person opened
/// it from a card, in "Ask Klopf" (`chat`) or beside this conversation (`klopf`). Klopf keeps
/// that until they are back, so that every step in the view shows the way back.
pub(super) fn came_from(shared: &Shared, c: &Contact, from: Option<&str>) {
    match from {
        Some("chat") => shared.chat.went_larger(&c.device_id),
        Some("klopf") => {
            if let Some(talk) = shared.asides.held(&c.device_id) {
                talk.went_larger(&c.device_id);
            }
        }
        _ => {}
    }
}

/// The way back from a full view of this contact to the card it was opened from. Empty
/// where it was not opened from a card. `chat_named`: the view shows a way back to "Ask
/// Klopf" already.
pub(super) fn way_back(shared: &Shared, c: &Contact, chat_named: bool) -> String {
    let line = |href: &str, says: &str, hint: &str| {
        format!(
            r##"<p class="back back--chat"><a href="{}">{}</a> <span class="quiet">{}</span></p>"##,
            esc(href),
            esc(says),
            esc(hint)
        )
    };
    let mut out = String::new();
    if !chat_named && shared.chat.is_larger(&c.device_id) {
        out.push_str(&line("/#last", text::BACK_TO_ASK_KLOPF, text::CHAT_BACK_HINT));
    }
    if shared.asides.held(&c.device_id).is_some_and(|t| t.is_larger(&c.device_id)) {
        out.push_str(&line(
            &format!("{}{}", asking(c), place(shared, c)),
            &text::chat_about_back(&c.display_name()),
            text::CHAT_ABOUT_BACK_HINT,
        ));
    }
    out
}
