//! Klopf's own conversation (SPEC-UI, U2 and U14, design 07), at `/`: the start page. What
//! belongs to no contact, and what the person asks Klopf ([`super::chat_ui`]).
//! The daily summary, a knock (Open the door, Not now, Block), the PIN check after opening,
//! a share that ends soon (30 more days, Let it end), and where a contact's decisions wait.
//! And the first start (12): two questions, then "That is all".
//!
//! What the person answered is stored as Klopf's message, so it stays in the stream. A PIN
//! is never stored: it shows once, in the answer to "Check with a PIN".

use std::{collections::HashMap, sync::Arc};

use axum::{
    extract::{Path, State},
    response::Response,
};
use chrono::{DateTime, Duration, Local, NaiveDate};

use super::{
    chat_ui::Asked,
    conversation::{Kind, day_line, event, klopf_bubble, local, reply, waiting_count, you_bubble},
    html::{Page, esc},
    side::KLOPF_ICON,
    text,
    ui::{Fields, render, stale, token_ok},
};
use crate::{
    daemon::{
        Shared, grants,
        linking::{self, LinkOutcome},
        pin,
    },
    proto::link::parse_device_id,
    store::{Contact, ContactState, KlopfMessage, klopf_kind as kind},
};

/// How many days Klopf's conversation shows.
const DAYS: i64 = 7;

/// What waits in Klopf's conversation.
pub struct Waits {
    /// Knocks the person has not answered, nor said "Not now" to.
    pub knocks: Vec<Contact>,
    /// Contacts whose door was opened here, not checked with a PIN, and no "Later".
    pub pin_offers: Vec<Contact>,
    pub ending: Vec<grants::Ending>,
    /// Own agents whose command is paused after too many starts.
    pub paused: Vec<String>,
    /// A profile picture an agent proposes.
    pub picture: Option<crate::daemon::picture::Proposal>,
}

impl Waits {
    pub fn count(&self) -> u64 {
        (self.knocks.len() + self.pin_offers.len() + self.ending.len() + self.paused.len()) as u64
            + u64::from(self.picture.is_some())
    }
}

pub fn waits(shared: &Shared) -> anyhow::Result<Waits> {
    let store = &shared.store;
    let mut knocks = vec![];
    let mut pin_offers = vec![];
    for c in store.contacts()? {
        match c.state {
            ContactState::PendingIn => {
                let later = store.last_klopf_message(&c.device_id, &[kind::KNOCK_LATER])?;
                if !later.is_some_and(|m| m.at >= c.created_at) {
                    knocks.push(c);
                }
            }
            ContactState::Accepted if !c.verified => {
                let last = store.last_klopf_message(&c.device_id, &[kind::OPENED, kind::PIN_SHOWN, kind::PIN_LATER])?;
                if last.is_some_and(|m| m.kind == kind::OPENED) {
                    pin_offers.push(c);
                }
            }
            _ => {}
        }
    }
    Ok(Waits {
        knocks,
        pin_offers,
        ending: grants::ending(shared)?,
        paused: store.paused_agents()?,
        picture: crate::daemon::picture::proposal(shared)?,
    })
}

/// What the page shows beyond the stream.
#[derive(Debug, Default, Clone)]
pub struct View {
    /// A PIN just made for a contact: (contact, the six digits). Shown once.
    pub pin: Option<(String, String)>,
    /// A sentence of Klopf's when a button could not do what it said.
    pub error: Option<String>,
    /// The first start just ended: the name and the computer's name the person gave.
    pub set_up: Option<(String, String)>,
    /// A button of Klopf's was pressed just now: the page stands at what came of it.
    pub answered: bool,
}

impl View {
    /// The place on the page where this shows what is new.
    pub fn place(&self) -> &'static str {
        match self {
            View { pin: Some(_), .. } => "#pin-shown",
            View { answered: true, .. } => "#news",
            _ => "",
        }
    }
}

fn date(t: &str) -> String {
    local(t).map(|t| t.format("%A, %-d %B").to_string()).unwrap_or_default()
}

/// Klopf's bubble with several lines; the first may be a heading.
fn lines_bubble(lines: &[&str], heading: bool) -> String {
    let mut inner = String::new();
    for (i, l) in lines.iter().enumerate() {
        if i == 0 && heading {
            inner.push_str(&format!("<h3>{}</h3>", esc(l)));
        } else {
            inner.push_str(&format!("<p>{}</p>", esc(l)));
        }
    }
    klopf_bubble(&inner, "")
}

/// One stored message: what was asked, the person's button, and what Klopf said.
fn message_html(m: &KlopfMessage) -> String {
    let mut out = String::new();
    let lines: Vec<&str> = m.body.lines().collect();
    if m.kind == kind::SUMMARY {
        return lines_bubble(&lines, true);
    }
    if let Some(about) = &m.about {
        out.push_str(&klopf_bubble(&format!(r#"<p class="quiet">{}</p>"#, esc(about)), ""));
    }
    if let Some(label) = &m.label {
        out.push_str(&you_bubble(label));
    }
    out.push_str(&lines_bubble(&lines, false));
    out
}

/// The things in Klopf's conversation since a time, oldest first, as (time, html).
fn history(shared: &Shared, since: &str) -> anyhow::Result<Vec<(chrono::DateTime<Local>, String)>> {
    let store = &shared.store;
    let mut items = vec![];
    let mut shown: HashMap<String, String> = HashMap::new();
    for m in store.klopf_messages(since)? {
        let Some(at) = local(&m.at) else { continue };
        if m.kind == kind::PIN_SHOWN
            && let Some(c) = &m.contact
        {
            shown.insert(c.clone(), m.at.clone());
        }
        items.push((at, message_html(&m)));
    }
    // A PIN shown here and typed on the other side: the check is done.
    for (contact, shown_at) in shown {
        let Some(c) = store.contact(&contact)? else { continue };
        let Some(verified) = c.verified_at.as_deref().filter(|v| *v >= shown_at.as_str()) else { continue };
        let Some(at) = local(verified) else { continue };
        items.push((at, event(Kind::You, &esc(&text::pin_checked(&c.display_name())), at, "")));
    }
    items.sort_by_key(|(at, _)| *at);
    Ok(items)
}

/// The contact in a knock, with what they call themselves isolated.
fn knock_sentence(c: &Contact) -> String {
    let name = c.name.clone().unwrap_or_else(|| c.display_name());
    let device = c.device_label.clone().unwrap_or_default();
    text::someone_knocks(&name, &device)
}

fn knock_html(c: &Contact, token: &str) -> String {
    let name = c.name.clone().unwrap_or_else(|| c.display_name());
    let device = c.device_label.clone().unwrap_or_default();
    let who = if device.trim().is_empty() {
        format!("<bdi>{}</bdi>", esc(&name))
    } else {
        format!("<bdi>{}</bdi> · <bdi>{}</bdi>", esc(&name), esc(&device))
    };
    let id = &c.device_id;
    let action = |a: &str| format!("/klopf/knock/{id}/{a}");
    format!(
        r#"{bubble}<div class="replies">{open}{later}{block}</div>"#,
        bubble = klopf_bubble(
            &format!(
                r#"<h3>{knocks}</h3><p>{before} {who}{after}</p><p>{expect}</p>"#,
                knocks = esc(text::KNOCK_HEADING),
                before = esc(text::KNOCK_BEFORE),
                after = esc(text::KNOCK_AFTER),
                expect = esc(&text::did_you_expect(&name)),
            ),
            "",
        ),
        open = reply(&action("open"), token, text::OPEN_THE_DOOR, "pill--primary", "/", &[]),
        later = reply(&action("later"), token, text::NOT_NOW, "", "/", &[]),
        block = reply(&action("block"), token, text::BLOCK, "pill--lock", "/", &[]),
    )
}

/// One thing in the stream.
struct Item {
    at: DateTime<Local>,
    html: String,
    /// What the person asked last, with the answer in full.
    last_asked: bool,
}

/// Klopf's conversation: the head, the stream, what waits, and the field for a question, as
/// one block of HTML. What Klopf said by itself and what the person asked stand in one stream,
/// by time. The days before today fold. What waits for a decision never does: it stands at the
/// end, or right above what the person asked last, if nothing came after that.
pub fn conversation(shared: &Shared, view: &View, asked: &Asked) -> anyhow::Result<String> {
    let token = shared.token();
    let today = Local::now().date_naive();
    let since_day = today - Duration::days(DAYS - 1);
    let since = since_day
        .and_hms_opt(0, 0, 0)
        .and_then(|t| t.and_local_timezone(Local).single())
        .map(|t| t.with_timezone(&chrono::Utc).to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_default();

    let mut items: Vec<Item> =
        history(shared, &since)?.into_iter().map(|(at, html)| Item { at, html, last_asked: false }).collect();
    for (i, (at, html)) in asked.turns.iter().enumerate() {
        items.push(Item { at: *at, html: html.clone(), last_asked: i + 1 == asked.turns.len() });
    }
    items.sort_by_key(|i| i.at);
    let ends_asked = items.last().is_some_and(|i| i.last_asked);
    if let Some(newest) = items.last_mut().filter(|_| view.answered && view.error.is_none() && !ends_asked) {
        newest.html = format!(r#"<div class="news" id="news">{}</div>"#, newest.html);
    }

    // What is of this moment, between the two.
    let mut stream = String::new();
    if let Some((name, device)) = &view.set_up {
        stream.push_str(&you_bubble(name));
        stream.push_str(&you_bubble(device));
        stream.push_str(&klopf_bubble(&format!("<p>{}</p>", esc(text::SETUP_DONE),), ""));
    }
    // Invites with a PIN that failed three times, or that a device without the PIN check
    // tried, in the last day.
    let day_ago = (chrono::Utc::now() - Duration::hours(24)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    for n in shared.store.invite_notices_since(&day_ago)? {
        let sentence = match &n.outdated_name {
            Some(name) => text::needs_update(name),
            None => text::PIN_FAILED_THREE_TIMES.to_owned(),
        };
        stream.push_str(&klopf_bubble(&format!("<p>{}</p>", esc(&sentence)), ""));
    }
    if let Some(e) = &view.error {
        let says = klopf_bubble(&format!("<p>{}</p>", esc(e)), "");
        stream.push_str(&format!(r#"<div class="news" id="news">{says}</div>"#));
    }

    // What a new person wants to do first, until they chose or said "Not now".
    let first = super::first_ui::question(shared)?;
    let asks_first = first.is_some();
    stream.push_str(&first.unwrap_or_default());

    // The PIN, once. A live refresh keeps it (`data-keep`) until the other side typed it.
    let checked: Vec<String> =
        shared.store.contacts()?.into_iter().filter(|c| c.verified).map(|c| c.device_id).collect();
    let pin_slot = match &view.pin {
        // With whose it is: it stays while other things happen above and below it.
        Some((contact, pin)) => {
            let name = shared.store.contact(contact)?.map(|c| c.display_name()).unwrap_or_default();
            format!(
                r#"<div id="pin-shown" data-keep data-invite="{contact}">{bubble}</div>"#,
                contact = esc(contact),
                bubble = klopf_bubble(
                    &format!(
                        r#"<p class="quiet">{}</p><p class="pin-digits">{}</p>"#,
                        esc(&text::pin_for(&name)),
                        esc(&crate::proto::pin::spaced(pin))
                    ),
                    ""
                ),
            )
        }
        None => format!(r#"<div id="pin-shown" data-keep data-used="{}"></div>"#, esc(&checked.join(" "))),
    };
    stream.push_str(&pin_slot);

    // What waits, at the end.
    let w = waits(shared)?;
    let mut waiting = String::new();
    for c in &w.knocks {
        waiting.push_str(&knock_html(c, token));
    }
    for c in &w.pin_offers {
        let name = c.display_name();
        let id = &c.device_id;
        waiting.push_str(&klopf_bubble(&format!("<p>{}</p>", esc(&text::check_really(&name))), ""));
        waiting.push_str(&format!(
            r#"<div class="replies">{}{}</div>"#,
            reply(&format!("/klopf/pin/{id}/show"), token, text::CHECK_WITH_PIN, "pill--primary", "/", &[]),
            reply(&format!("/klopf/pin/{id}/later"), token, text::LATER, "", "/", &[]),
        ));
    }
    for e in &w.ending {
        let id = &e.grant.id;
        let end = date(e.grant.expires_at.as_deref().unwrap_or_default());
        waiting.push_str(&klopf_bubble(
            &format!(
                r#"<h3>{}</h3><p class="quiet">{}</p>"#,
                esc(&text::share_ends_soon(&e.name, &e.grant.label, e.days)),
                esc(&text::share_ends_on(&end))
            ),
            "",
        ));
        waiting.push_str(&format!(
            r#"<div class="replies">{}{}</div>"#,
            reply(&format!("/klopf/ending/{id}/extend"), token, text::MORE_30_DAYS, "pill--primary", "/", &[]),
            reply(&format!("/klopf/ending/{id}/let-end"), token, text::LET_IT_END, "", "/", &[]),
        ));
    }
    for name in &w.paused {
        let limit = shared.store.pause_limit(name)?;
        waiting.push_str(&klopf_bubble(&format!("<p>{}</p>", esc(&text::command_paused(name, limit))), ""));
        waiting.push_str(&format!(
            r#"<div class="replies">{}</div>"#,
            reply(&format!("/agents/{name}/resume"), token, text::RESUME, "pill--primary", "home", &[]),
        ));
    }
    if let Some(p) = &w.picture {
        let body = match &p.picture {
            Some(_) => format!(
                r#"<p>{}</p><img class="proposed-picture" src="/pictures/proposed?v={}" alt="">"#,
                esc(&text::picture_proposed(&p.agent)),
                shared.rev()
            ),
            None => format!("<p>{}</p>", esc(&text::picture_removal_proposed(&p.agent))),
        };
        waiting.push_str(&klopf_bubble(&body, ""));
        waiting.push_str(&format!(
            r#"<div class="replies">{}{}</div>"#,
            reply("/klopf/picture/proposed/use", token, text::PICTURE_TAKE, "pill--primary", "/", &[]),
            reply("/klopf/picture/proposed/decline", token, text::PICTURE_DECLINE, "", "/", &[]),
        ));
    }
    let n = w.count();

    // Where the decisions of contacts wait: in their own conversations.
    let mut elsewhere = String::new();
    let mut theirs = 0;
    for c in shared.store.contacts()?.into_iter().filter(|c| c.state == ContactState::Accepted) {
        let k = waiting_count(shared, &c)?;
        if k == 0 {
            continue;
        }
        theirs += k;
        let name = c.display_name();
        elsewhere.push_str(&klopf_bubble(
            &format!(
                r#"<p>{}</p><div class="replies replies--left"><a class="pill" href="/contacts/{}">{}</a></div>"#,
                esc(&text::klopf_waits_in(&name, k)),
                esc(&c.device_id),
                esc(&text::open_conversation(&name)),
            ),
            "",
        ));
    }

    let pill = if n > 0 {
        format!(r##"<a class="waits" href="#waiting">{}</a>"##, esc(&text::decisions_wait_below(n)))
    } else if theirs > 0 {
        format!(r##"<a class="waits" href="#elsewhere">{}</a>"##, esc(&text::waits_elsewhere(theirs)))
    } else {
        format!(r#"<p class="waits waits--none">{}</p>"#, esc(text::NOTHING_WAITS))
    };
    let waiting = if waiting.is_empty() {
        String::new()
    } else {
        format!(r#"<div id="waiting" class="waiting" data-start="here">{waiting}</div>"#)
    };
    if !elsewhere.is_empty() {
        elsewhere = format!(r#"<div id="elsewhere" class="waiting" data-start="here">{elsewhere}</div>"#);
    }
    let mut now = format!("{stream}{elsewhere}{waiting}");
    if asked.turns.is_empty() && !asks_first {
        now.push_str(&super::chat_ui::welcome(shared));
    }

    // With nothing to decide the page opens at its end, where the field is.
    if !ends_asked && !asks_first && n + theirs == 0 {
        now.push_str(r#"<span data-start="end" hidden></span>"#);
    }

    // The days before today fold, up to what the person asked last.
    let today_from = items.iter().position(|i| i.at.date_naive() >= today).unwrap_or(items.len());
    let folded = items.iter().position(|i| i.last_asked).map_or(today_from, |last| last.min(today_from));
    let rows = |items: &[Item], between: &str| {
        let mut out = String::new();
        let mut last_day: Option<NaiveDate> = None;
        for i in items {
            if i.last_asked && ends_asked {
                out.push_str(between);
            }
            let day = i.at.date_naive();
            if last_day != Some(day) {
                out.push_str(&day_line(day, today));
                last_day = Some(day);
            }
            // The page opens here when nothing waits and nothing came after it.
            if i.last_asked && ends_asked && n + theirs == 0 {
                out.push_str(&format!(r#"<div class="news" data-start="here">{}</div>"#, i.html));
            } else {
                out.push_str(&i.html);
            }
        }
        out
    };
    let before = match folded {
        0 => String::new(),
        _ => format!(
            r#"<details class="before" id="klopf-before"><summary>{}</summary><div class="news">{}</div></details>"#,
            esc(text::KLOPF_BEFORE),
            rows(&items[..folded], "")
        ),
    };
    let rest = rows(&items[folded..], &now);
    let now = if ends_asked { "" } else { &now };
    // What waits stands above the answer then: one click away from the field.
    let still = if ends_asked && n + theirs > 0 {
        format!(
            r#"<p class="askbox__waits"><a class="waits" href="{}">{}</a></p>"#,
            if n > 0 { "#waiting" } else { "#elsewhere" },
            esc(&text::waits_elsewhere(n + theirs))
        )
    } else {
        String::new()
    };
    Ok(format!(
        r#"<header class="head"><div class="head__top"><div class="head__who">{KLOPF_ICON}<div><h1 class="head__name">{brand}</h1><span class="head__sub">{sub}</span></div></div></div></header><div class="stream" id="klopf">{pill}{before}{rest}{now}</div><div class="askbox" id="ask">{still}{foot}</div>"#,
        brand = esc(text::BRAND),
        sub = esc(text::CHAT_SUB),
        foot = asked.foot,
    ))
}

/// A button in Klopf's conversation: `/klopf/{what}/{key}/{action}`.
pub(super) async fn action(
    State(shared): State<Arc<Shared>>,
    Path((what, key, action)): Path<(String, String, String)>,
    axum::Form(f): Fields,
) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let view = act(&shared, &what, &key, &action).await.map(|v| View { answered: true, ..v });
    render(&shared, view.and_then(|v| super::ui::home_with_klopf(&shared, v)))
}

async fn act(shared: &Arc<Shared>, what: &str, key: &str, action: &str) -> anyhow::Result<View> {
    let store = &shared.store;
    let mut view = View::default();
    match what {
        "knock" => {
            let Some(c) = store.contact(key)?.filter(|c| c.state == ContactState::PendingIn) else {
                view.error = Some(text::KNOCK_GONE.to_owned());
                return Ok(view);
            };
            let about = knock_sentence(&c);
            let name = c.name.clone().unwrap_or_else(|| c.display_name());
            match action {
                "open" => {
                    let Some(device) = parse_device_id(&c.device_id) else { return Ok(view) };
                    match linking::open(shared, device).await {
                        Ok(r) if r.outcome == LinkOutcome::Linked => {
                            let name = r.contact.as_ref().map(Contact::display_name).unwrap_or(name);
                            store.add_klopf_message(
                                kind::OPENED,
                                Some(&c.device_id),
                                Some(text::OPEN_THE_DOOR),
                                Some(&about),
                                &text::door_opened(&name),
                            )?;
                            shared.bump();
                        }
                        Ok(_) => view.error = Some(text::KNOCKED.to_owned()),
                        Err(e) => view.error = Some(e.to_string()),
                    }
                }
                "later" => {
                    store.add_klopf_message(
                        kind::KNOCK_LATER,
                        Some(&c.device_id),
                        Some(text::NOT_NOW),
                        Some(&about),
                        text::KNOCK_WAITS,
                    )?;
                    shared.bump();
                }
                "block" => {
                    linking::refuse_contact(shared, &c.device_id, ContactState::Blocked)?;
                    store.add_klopf_message(
                        kind::BLOCKED,
                        Some(&c.device_id),
                        Some(text::BLOCK),
                        Some(&about),
                        text::KNOCK_BLOCKED,
                    )?;
                    shared.bump();
                }
                _ => {}
            }
        }
        "pin" => {
            let Some(c) = store.contact(key)?.filter(|c| c.state == ContactState::Accepted) else {
                return Ok(view);
            };
            let name = c.display_name();
            match action {
                "show" => {
                    let (digits, _) = pin::create_contact_pin(shared, &c.device_id)?;
                    let body = format!("{}\n{}", text::tell_pin(&name), text::PIN_WORKS_10);
                    store.add_klopf_message(
                        kind::PIN_SHOWN,
                        Some(&c.device_id),
                        Some(text::CHECK_WITH_PIN),
                        None,
                        &body,
                    )?;
                    view.pin = Some((c.device_id.clone(), digits));
                }
                "later" => {
                    store.add_klopf_message(
                        kind::PIN_LATER,
                        Some(&c.device_id),
                        Some(text::LATER),
                        None,
                        &text::pin_later(&name),
                    )?;
                    shared.bump();
                }
                _ => {}
            }
        }
        "ending" => {
            let Some(e) = grants::ending(shared)?.into_iter().find(|e| e.grant.id == key) else {
                return Ok(view);
            };
            let about = format!(
                "{} {}",
                text::share_ends_soon(&e.name, &e.grant.label, e.days),
                text::share_ends_on(&date(e.grant.expires_at.as_deref().unwrap_or_default()))
            );
            match action {
                "extend" => match grants::extend_30(shared, key)? {
                    Ok(g) => {
                        let body = text::share_extended(&e.name, &date(g.expires_at.as_deref().unwrap_or_default()));
                        store.add_klopf_message(
                            kind::EXTENDED,
                            Some(&g.contact),
                            Some(text::MORE_30_DAYS),
                            Some(&about),
                            &body,
                        )?;
                    }
                    Err(err) => view.error = Some(err.to_string()),
                },
                "let-end" => {
                    grants::let_end(shared, key)?;
                    let body = text::share_let_end(&e.name, &date(e.grant.expires_at.as_deref().unwrap_or_default()));
                    store.add_klopf_message(
                        kind::LET_END,
                        Some(&e.grant.contact),
                        Some(text::LET_IT_END),
                        Some(&about),
                        &body,
                    )?;
                }
                _ => {}
            }
            shared.bump();
        }
        "picture"
            if matches!(action, "use" | "decline") && !crate::daemon::picture::decide(shared, action == "use")? =>
        {
            view.error = Some(text::PICTURE_PROPOSAL_GONE.to_owned());
        }
        _ => {}
    }
    Ok(view)
}

/// The first start (12): Klopf says hello and asks two questions, one per page. Nothing is
/// stored before the second answer.
pub fn first_start(token: &str, name: Option<&str>, error: Option<&str>, typed_device: Option<&str>) -> Page {
    let mut stream = lines_bubble(&[text::SETUP_HELLO, text::SETUP_ABOUT], true);
    let error = error.map(|e| klopf_bubble(&format!("<p>{}</p>", esc(e)), "")).unwrap_or_default();
    match name {
        None => {
            stream.push_str(&lines_bubble(&[text::SETUP_Q_NAME, text::SETUP_Q_NAME_WHY], true));
            stream.push_str(&error);
            stream.push_str(&format!(
                r#"<form class="answer" method="post" action="/setup"><input type="hidden" name="token" value="{token}"><input type="hidden" name="step" value="name"><label class="field-label" for="name">{label}</label><input class="field" id="name" name="name" maxlength="64" required autofocus autocomplete="name" placeholder="{label}"><button class="pill pill--primary">{go}</button></form>"#,
                token = esc(token),
                label = esc(text::SETUP_YOUR_NAME),
                go = esc(text::CONTINUE),
            ));
        }
        Some(name) => {
            stream.push_str(&lines_bubble(&[text::SETUP_Q_NAME, text::SETUP_Q_NAME_WHY], true));
            stream.push_str(&you_bubble(name));
            stream.push_str(&lines_bubble(&[text::SETUP_Q_DEVICE, text::SETUP_Q_DEVICE_WHY], true));
            stream.push_str(&error);
            let device = typed_device.map(str::to_owned).unwrap_or_else(crate::daemon::settings::default_device_label);
            stream.push_str(&format!(
                r#"<form class="answer" method="post" action="/setup"><input type="hidden" name="token" value="{token}"><input type="hidden" name="next" value="/"><input type="hidden" name="name" value="{name}"><label class="field-label" for="device_label">{label}</label><input class="field" id="device_label" name="device_label" value="{device}" maxlength="64" autofocus placeholder="{label}"><button class="pill pill--primary">{go}</button></form>"#,
                token = esc(token),
                name = esc(name),
                label = esc(text::SETUP_THIS_COMPUTER),
                device = esc(&device),
                go = esc(text::CONTINUE),
            ));
        }
    }
    Page {
        nav: super::html::Nav::None,
        kind: "setup",
        url: "/".to_owned(),
        live: None,
        side: false,
        body: format!(
            r#"<header class="head"><div class="head__top"><div class="head__who">{KLOPF_ICON}<div><h1 class="head__name">{brand}</h1><span class="head__sub">{sub}</span></div></div></div></header><div class="stream">{stream}</div>"#,
            brand = esc(text::BRAND),
            sub = esc(text::NOT_SET_UP),
        ),
    }
}
