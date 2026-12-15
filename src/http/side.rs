//! The side list of the portal (SPEC-UI): Klopf's own row on top, then every accepted
//! contact, those with something waiting first, then by the time of their last event.

use std::collections::HashMap;

use chrono::{DateTime, Local};

use super::{api::Status, html::esc, text};
use crate::{
    daemon::Shared,
    store::{Contact, ContactState, Reach},
};

/// The mark beside a contact's name and its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mark {
    /// The last exchange succeeded, at this local time.
    Reached(DateTime<Local>),
    /// Something waits for them and the last try failed, since this local time.
    Unreachable(DateTime<Local>),
    /// The person locked the contact.
    Locked,
    /// Klopf has never reached them.
    None,
}

impl Mark {
    pub fn of(c: &Contact, reach: &Reach) -> Mark {
        let local = |t: &Option<String>| {
            t.as_deref().and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map(|t| t.with_timezone(&Local))
        };
        if c.locked {
            Mark::Locked
        } else if let (Some(since), true) = (local(&reach.unreachable_since), reach.queued > 0) {
            Mark::Unreachable(since)
        } else if let Some(at) = local(&reach.reached_at) {
            Mark::Reached(at)
        } else {
            Mark::None
        }
    }

    /// The words beside the mark, against today.
    pub fn words(&self, today: chrono::NaiveDate) -> Option<String> {
        let when = |t: &DateTime<Local>| {
            if t.date_naive() == today { t.format("%H:%M").to_string() } else { t.format("%-d %b").to_string() }
        };
        match self {
            Mark::Reached(t) => Some(text::reached(&when(t))),
            Mark::Unreachable(t) => Some(text::not_reachable_since(&when(t))),
            Mark::Locked => Some(text::LOCKED_BY_YOU.to_owned()),
            Mark::None => None,
        }
    }

    fn class(&self) -> Option<&'static str> {
        match self {
            Mark::Reached(_) => Some("mark mark--reached"),
            Mark::Unreachable(_) => Some("mark mark--unreachable"),
            Mark::Locked | Mark::None => None,
        }
    }
}

/// Which row is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Current {
    Klopf,
    /// "Ask Klopf", the preview.
    Chat,
    Contact(String),
    /// A page under Advanced.
    Advanced,
    None,
}

impl Current {
    /// From the address of the page.
    pub fn of(url: &str) -> Current {
        let path = url.split(['?', '#']).next().unwrap_or("");
        if path == "/" {
            return Current::Klopf;
        }
        if path == "/chat" {
            return Current::Chat;
        }
        match path.strip_prefix("/contacts/").map(|rest| rest.split('/').next().unwrap_or("")) {
            Some(id) if !id.is_empty() => Current::Contact(id.to_owned()),
            _ => Current::None,
        }
    }
}

pub(super) struct Row {
    pub contact: Contact,
    pub mark: Mark,
    pub waiting: u64,
    /// Notes to the person not seen yet.
    pub new_notes: u64,
    queued: u64,
    last: Option<String>,
}

/// The first letter or digit of a name, for the avatar. Marks such as a right-to-left
/// override are skipped.
pub fn initial(name: &str) -> String {
    name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".to_owned())
}

/// One of three colours, the same for a contact on every page.
fn tint(device_id: &str) -> &'static str {
    match device_id.bytes().fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32)) % 3 {
        0 => "",
        1 => " avatar--pink",
        _ => " avatar--yellow",
    }
}

const LOCK_ICON: &str = r#"<svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true" class="icon"><rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V8a4 4 0 0 1 8 0v3"/></svg>"#;

/// The Klopf mark, drawn in the text colour so that it follows the theme.
pub const KLOPF_ICON: &str = r#"<svg class="klopf-icon" viewBox="665.5 264.5 360 360" width="44" height="44" aria-hidden="true"><rect class="plate" rx="80" x="665.5" y="264.5" width="360" height="360"/><path class="face" d="M845,311A142,133.5 0 1 1 845,578A142,133.5 0 1 1 845,311Z"/><circle class="look" cx="845.5" cy="387" r="25.5"/><circle class="change" cx="845.5" cy="443" r="25.5"/><circle class="refused" cx="845.5" cy="499" r="25.5"/></svg>"#;

/// "Ask Klopf": a speech bubble with Klopf's three dots, in the text colour.
const ASK_ICON: &str = r#"<span class="avatar avatar--ask" aria-hidden="true"><svg viewBox="0 0 24 24" width="22" height="22" class="icon"><path d="M4 5h16v11H10l-5 4v-4H4z"/><circle class="dot" cx="8.5" cy="10.5" r="1.1"/><circle class="dot" cx="12" cy="10.5" r="1.1"/><circle class="dot" cx="15.5" cy="10.5" r="1.1"/></svg></span>"#;

/// The word mark, drawn in the text colour.
const LOGO: &str = r#"<svg class="logo" viewBox="227 166 1323 554" role="img" aria-label="Klopf"><path class="ink" d="M287,226H373V406L462,317H571L453,435L575,574H462L373,470V574H287Z"/><path class="ink" d="M591,226H677V574H591Z"/><path class="ink" d="M845,311A142,133.5 0 1 1 845,578A142,133.5 0 1 1 845,311Z"/><path class="ink" d="M1014,317H1100V660H1014ZM1177,313A126,132.5 0 1 1 1177,578A126,132.5 0 1 1 1177,313ZM1158,390A58,56 0 1 0 1158,502A58,56 0 1 0 1158,390Z"/><path class="ink" d="M1348,574V386H1313V322H1348V307A88,80 0 0 1 1436,227H1490V290H1437V322H1490V386H1434V574Z"/><circle class="look" cx="845.5" cy="387" r="25.5"/><circle class="change" cx="845.5" cy="443" r="25.5"/><circle class="refused" cx="845.5" cy="499" r="25.5"/></svg>"#;

/// The rows below Klopf's, in their order: something waiting first, then the newest event.
pub(super) fn rows(shared: &Shared) -> anyhow::Result<Vec<Row>> {
    let store = &shared.store;
    let reach = store.reach()?;
    let last = store.last_activity()?;
    let mut waiting: HashMap<String, u64> = HashMap::new();
    for a in store.waiting_approvals()? {
        *waiting.entry(a.contact).or_default() += 1;
    }
    // Held messages and asks, and asks for a folder, wait in the contact's conversation too.
    for h in super::asks::held_items(shared)? {
        *waiting.entry(h.contact).or_default() += 1;
    }
    for a in store.open_asks()? {
        *waiting.entry(a.contact).or_default() += 1;
    }
    // A note's file waits for "Get the file" or "Not now"; a note not seen yet is new.
    let mut new_notes: HashMap<String, u64> = HashMap::new();
    for o in super::notes::open_notes(shared)? {
        *waiting.entry(o.contact.clone()).or_default() += o.files;
        new_notes.insert(o.contact, o.new);
    }
    let mut rows: Vec<Row> = store
        .contacts()?
        .into_iter()
        .filter(|c| c.state == ContactState::Accepted)
        .map(|c| {
            let r = reach.get(&c.device_id).cloned().unwrap_or_default();
            Row {
                mark: Mark::of(&c, &r),
                waiting: waiting.get(&c.device_id).copied().unwrap_or(0),
                new_notes: new_notes.get(&c.device_id).copied().unwrap_or(0),
                queued: r.queued,
                last: last.get(&c.device_id).cloned(),
                contact: c,
            }
        })
        .collect();
    order(&mut rows);
    Ok(rows)
}

fn order(rows: &mut [Row]) {
    let key = |r: &Row| r.last.clone().unwrap_or_else(|| r.contact.created_at.chars().take(19).collect());
    let asks = |r: &Row| r.waiting + r.new_notes > 0;
    rows.sort_by(|a, b| asks(b).cmp(&asks(a)).then_with(|| key(b).cmp(&key(a))));
}

/// The side list, for every page of the portal.
pub fn side_list(shared: &Shared, status: &Status, current: &Current) -> anyhow::Result<String> {
    let today = Local::now().date_naive();
    let mut out = String::new();

    // The head: the logo and this computer.
    let me = [status.name.as_deref(), status.device_label.as_deref()]
        .into_iter()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .map(|s| format!("<bdi>{}</bdi>", esc(s)))
        .collect::<Vec<_>>();
    let (word, sentence, offline) = if status.online {
        (text::ONLINE_WORD, text::ONLINE, "")
    } else {
        (text::OFFLINE_WORD, text::OFFLINE, " is-offline")
    };
    let mut who = me;
    who.push(esc(word));
    out.push_str(&format!(
        r#"<div class="side-head"><div class="side-head__top"><a href="/" class="logo-link">{LOGO}</a>{theme}</div><span class="own-status{offline}" title="{sentence}">{who}</span></div><h2 class="caps">{heading}</h2><ul class="side-list" role="list">"#,
        theme = super::html::theme_button(),
        sentence = esc(sentence),
        who = who.join(" · "),
        heading = esc(text::SIDE_HEADING),
    ));

    // Klopf's own row.
    let waits = super::klopf_ui::waits(shared)?;
    let (knocks, ending) = (waits.knocks.len() as u64, waits.ending.len() as u64);
    let klopf_badge = waits.count();
    let rows = rows(shared)?;
    let theirs: u64 = rows.iter().map(|r| r.waiting).sum();
    let klopf_last = if knocks > 0 {
        text::side_knocks(knocks)
    } else if !waits.pin_offers.is_empty() {
        text::check_really(&waits.pin_offers[0].display_name())
    } else if ending > 0 {
        text::side_ending(ending)
    } else if theirs > 0 {
        text::waits_elsewhere(theirs)
    } else {
        text::NOTHING_WAITS.to_owned()
    };
    out.push_str(&row_html(RowView {
        href: "/".to_owned(),
        current: *current == Current::Klopf,
        avatar: KLOPF_ICON.to_owned(),
        name: esc(text::BRAND),
        status: esc(text::KLOPF_ROW),
        last: esc(&klopf_last),
        badge: klopf_badge,
        badge_label: text::side_badge(klopf_badge),
    }));
    // The way into the preview "Ask Klopf": a row of its own, so that `/` stays as it is.
    out.push_str(&row_html(RowView {
        href: "/chat".to_owned(),
        current: *current == Current::Chat,
        avatar: ASK_ICON.to_owned(),
        name: esc(text::CHAT_ROW),
        status: esc(text::CHAT_ROW_STATUS),
        last: String::new(),
        badge: 0,
        badge_label: String::new(),
    }));

    for r in rows {
        let c = &r.contact;
        let name = c.display_name();
        let words = r.mark.words(today);
        // Names and labels from another computer sit in <bdi>: a right-to-left mark in them
        // must not turn the rest of the line around.
        let status = [
            c.device_label.as_deref().filter(|l| !l.trim().is_empty()).map(|l| format!("<bdi>{}</bdi>", esc(l))),
            words.map(|w| esc(&w)),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let avatar = if c.locked {
            format!(r#"<span class="avatar avatar--locked">{LOCK_ICON}</span>"#)
        } else {
            let mark = r.mark.class().map(|m| format!(r#"<span class="{m}"></span>"#)).unwrap_or_default();
            format!(
                r#"<span class="avatar{tint}" aria-hidden="true">{letter}{mark}</span>"#,
                tint = tint(&c.device_id),
                letter = esc(&initial(&name)),
            )
        };
        let last = if c.locked {
            text::side_locked(&name)
        } else if r.waiting > 0 {
            text::side_waits(r.waiting, r.new_notes)
        } else if r.queued > 0 {
            text::side_queued(r.queued)
        } else {
            super::conversation::last_line(shared, c)?.unwrap_or_default()
        };
        out.push_str(&row_html(RowView {
            href: format!("/contacts/{}", esc(&c.device_id)),
            current: *current == Current::Contact(c.device_id.clone()),
            avatar,
            name: format!("<bdi>{}</bdi>", esc(&name)),
            status,
            last: if c.locked { text::side_locked(&format!("<bdi>{}</bdi>", esc(&name))) } else { esc(&last) },
            badge: r.waiting + r.new_notes,
            badge_label: text::side_badge_with_notes(r.waiting, r.new_notes),
        }));
    }
    out.push_str("</ul>");

    out.push_str(&format!(
        r#"<p class="legend"><span class="legend__item"><span class="dot-mark dot-mark--reached" aria-hidden="true"></span>{reached}</span><span class="legend__item"><span class="dot-mark dot-mark--unreachable" aria-hidden="true"></span>{unreachable}</span></p><a class="link-new" href="/link">{link}</a><a class="side-advanced" href="/advanced"{current}>{advanced}{badge}</a>"#,
        reached = esc(text::LEGEND_REACHED),
        unreachable = esc(text::LEGEND_UNREACHABLE),
        link = esc(text::LINK_NEW),
        current = if *current == Current::Advanced { r#" aria-current="page""# } else { "" },
        advanced = esc(text::ADVANCED),
        badge = if status.unread > 0 {
            format!(
                r#" <span class="badge" aria-label="{what}" title="{what}">{n}</span>"#,
                n = status.unread,
                what = esc(&text::unread_of_agents(status.unread))
            )
        } else {
            String::new()
        },
    ));
    Ok(out)
}

struct RowView {
    href: String,
    current: bool,
    avatar: String,
    name: String,
    status: String,
    last: String,
    badge: u64,
    badge_label: String,
}

fn row_html(v: RowView) -> String {
    let current = if v.current { r#" aria-current="page""# } else { "" };
    let badge = if v.badge > 0 {
        format!(r#"<span class="badge" aria-label="{}">{}</span>"#, esc(&v.badge_label), v.badge)
    } else {
        String::new()
    };
    let last =
        if v.last.is_empty() { String::new() } else { format!(r#"<span class="side-row__last">{}</span>"#, v.last) };
    format!(
        r#"<li><a class="side-row" href="{href}"{current}>{avatar}<span class="side-row__text"><span class="side-row__name">{name}</span><span class="side-row__status">{status}</span>{last}</span>{badge}</a></li>"#,
        href = v.href,
        avatar = v.avatar,
        name = v.name,
        status = v.status,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contact(id: &str, created: &str) -> Contact {
        Contact {
            device_id: id.into(),
            name: Some(id.into()),
            device_label: None,
            card_version: None,
            nickname: None,
            state: ContactState::Accepted,
            linked_via: None,
            created_at: created.into(),
            updated_at: created.into(),
            invite: None,
            next_knock_at: None,
            knock_tries: 0,
            verified_at: None,
            verified: false,
            hold_outgoing: false,
            hold_incoming: false,
            may_propose: false,
            locked: false,
            max_days: 7,
        }
    }

    fn row(id: &str, waiting: u64, last: Option<&str>) -> Row {
        Row {
            contact: contact(id, "2026-12-01T00:00:00Z"),
            mark: Mark::None,
            waiting,
            new_notes: 0,
            queued: 0,
            last: last.map(Into::into),
        }
    }

    #[test]
    fn waiting_first_then_the_newest_event() {
        let mut rows = vec![
            row("old", 0, Some("2026-12-02T10:00:00")),
            row("new", 0, Some("2026-12-09T10:00:00")),
            row("waits-old", 1, Some("2026-12-01T10:00:00")),
            row("never", 0, None),
            row("waits-new", 2, Some("2026-12-08T10:00:00")),
        ];
        order(&mut rows);
        let ids: Vec<_> = rows.iter().map(|r| r.contact.device_id.as_str()).collect();
        assert_eq!(ids, ["waits-new", "waits-old", "new", "old", "never"]);
    }

    #[test]
    fn the_four_marks() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
        let at = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Local);
        let now = Local::now();
        let reached_today = Mark::Reached(now);
        assert_eq!(reached_today.words(now.date_naive()), Some(format!("reached {}", now.format("%H:%M"))));
        assert_eq!(Mark::Reached(at("2026-12-09T12:00:00Z")).words(today), Some("reached 9 Dec".into()));
        let since = Mark::Unreachable(now);
        assert_eq!(since.words(now.date_naive()), Some(format!("not reachable since {}", now.format("%H:%M"))));
        assert_eq!(Mark::Locked.words(today), Some("locked by you".into()));
        assert_eq!(Mark::None.words(today), None);

        let mut c = contact("a", "2026-12-01T00:00:00Z");
        let reach = |reached: Option<&str>, since: Option<&str>, queued| Reach {
            reached_at: reached.map(Into::into),
            unreachable_since: since.map(Into::into),
            queued,
        };
        assert!(matches!(Mark::of(&c, &reach(Some("2026-12-11T09:05:00Z"), None, 0)), Mark::Reached(_)));
        // A failed try with nothing queued is not shown.
        assert!(matches!(
            Mark::of(&c, &reach(Some("2026-12-11T09:05:00Z"), Some("2026-12-11T10:00:00Z"), 0)),
            Mark::Reached(_)
        ));
        assert!(matches!(
            Mark::of(&c, &reach(Some("2026-12-11T09:05:00Z"), Some("2026-12-11T10:00:00Z"), 1)),
            Mark::Unreachable(_)
        ));
        assert_eq!(Mark::of(&c, &reach(None, None, 0)), Mark::None);
        c.locked = true;
        assert_eq!(Mark::of(&c, &reach(Some("2026-12-11T09:05:00Z"), Some("2026-12-11T10:00:00Z"), 1)), Mark::Locked);
    }

    #[test]
    fn the_open_row_from_the_address() {
        assert_eq!(Current::of("/"), Current::Klopf);
        assert_eq!(Current::of("/chat#last"), Current::Chat);
        assert_eq!(Current::of("/contacts/abc"), Current::Contact("abc".into()));
        assert_eq!(Current::of("/contacts/abc/share?x=1"), Current::Contact("abc".into()));
        assert_eq!(Current::of("/contacts"), Current::None);
        assert_eq!(Current::of("/agents"), Current::None);
    }

    #[test]
    fn initials_skip_marks() {
        assert_eq!(initial("ben"), "B");
        assert_eq!(initial("\u{202E}<carla"), "C");
        assert_eq!(initial("ölaf"), "Ö");
        assert_eq!(initial("<>"), "?");
    }
}
