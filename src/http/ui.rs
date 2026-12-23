//! The web UI: server-rendered pages and the form actions behind them.
//!
//! Every form posts to a page route with the page token as a hidden field, and the answer is
//! the page again, with feedback next to the control that caused it. The script turns this
//! into an in-place update; without the script, the browser shows the answered page.

use std::{collections::HashMap, sync::Arc};

use axum::{
    Form, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};

use super::{
    api::{self, read_status},
    files_ui::{self, FileItem, FileWords, Show},
    html::{
        Nav, Page, avatar, avatar_of, button_form, copy_block, copy_line, direction, esc, feedback, form, id_line,
        layout, linked, switch,
    },
    run_ui, share, text,
    waiting_ui::{self, PinView},
};
use crate::{
    daemon::{
        Shared, agents, grants,
        linking::{self, Invite, LinkError, LinkOutcome},
        running,
        settings::{self, SettingsUpdate},
        writers,
    },
    proto::link::{address_link, address_text, parse_device_id, parse_target},
    proto::msg::AgentInfo,
    store::{ALL, ActivityFilter, Agent, Contact, ContactState, LinkedVia, Message, Progressed},
};

pub(super) type Fields = Form<HashMap<String, String>>;

const CSS: &str = include_str!("static/app.css");
const JS: &str = include_str!("static/app.js");
const THEME_JS: &str = include_str!("static/theme.js");
/// The icon of the browser tab, the same as on the website, and as a picture for a browser
/// that takes no SVG.
const ICON: &str = include_str!("static/icon.svg");
const ICON_PNG: &[u8] = include_bytes!("static/icon.png");
/// The two fonts of the portal, served from this computer: no request leaves it (SPEC-UI).
const FONT_TEXT: &[u8] = include_bytes!("static/fonts/BricolageGrotesque-opsz-wdth-wght.ttf");
const FONT_MONO: &[u8] = include_bytes!("static/fonts/JetBrainsMono-wght.ttf");
const FONT_TEXT_LICENSE: &str = include_str!("static/fonts/OFL-BricolageGrotesque.txt");
const FONT_MONO_LICENSE: &str = include_str!("static/fonts/OFL-JetBrainsMono.txt");

pub fn routes() -> Router<Arc<Shared>> {
    Router::new()
        .route("/", get(home))
        .route("/advanced", get(computer))
        .route("/setup", post(setup))
        .route("/first", post(super::first_ui::choose))
        .route("/klopf/{what}/{key}/{action}", post(super::klopf_ui::action))
        .route("/chat", get(super::chat_ui::chat_get).post(super::chat_ui::chat_post))
        .route("/chat/clear", post(super::chat_ui::chat_clear))
        .route("/chat/lead", post(super::chat_ui::chat_lead))
        .route("/invite", post(invite))
        .route("/link", get(super::link_ui::start).post(link))
        .route("/link/invite", post(super::link_ui::invite))
        .route("/link/have", post(super::link_ui::have))
        .route("/settings/invite-only", post(invite_only))
        .route("/settings/notify-waiting", post(notify_waiting))
        .route("/advanced/programs/check", post(check_writers))
        .route("/settings/limit", post(set_limit))
        .route("/settings/names", post(set_names))
        .route("/settings/picture", post(set_picture))
        .route("/pictures/me", get(own_picture))
        .route("/pictures/proposed", get(proposed_picture))
        .route("/pictures/{id}", get(contact_picture))
        .route("/i", get(landing))
        .route("/c", get(landing))
        .route("/people", get(people))
        .route("/contacts", get(contacts))
        .route("/contacts/{id}", get(super::conversation::conversation_get))
        .route("/contacts/{id}/sheet", get(contact))
        .route("/contacts/{id}/advanced", get(contact_advanced))
        .route("/contacts/{id}/share", get(share::share_get).post(share::share_post))
        .route("/contacts/{id}/ask", get(waiting_ui::ask_get).post(waiting_ui::ask_post))
        .route("/contacts/{id}/note", post(super::notes::note_post))
        .route("/contacts/{id}/klopf", post(super::chat_about::ask_post))
        .route("/contacts/{id}/klopf/clear", post(super::chat_about::clear_post))
        .route("/contacts/{id}/notes/{seq}/{action}", post(super::notes::note_action))
        .route("/fetches/{seq}/reveal", post(super::notes::reveal_post))
        .route("/contacts/{id}/work", get(super::work_ui::work_get))
        .route("/contacts/{id}/folders", get(super::folders_ui::folders_get))
        .route("/contacts/{id}/folders/{action}", post(super::folders_ui::folders_post))
        .route("/contacts/{id}/work/new", get(super::work_ui::draft_get))
        .route("/contacts/{id}/work/new/{action}", post(super::work_ui::draft_post))
        .route("/contacts/{id}/work/{action}", post(super::work_ui::work_post))
        .route("/contacts/{id}/{action}", post(contact_action))
        .route("/agents", get(agents))
        .route("/agents/add", post(add_agent))
        .route("/agents/{name}/visibility", post(agent_visibility))
        .route("/agents/{name}/on-message", post(run_ui::save))
        .route("/agents/{name}/resume", post(run_ui::resume))
        .route("/agents/{name}/script", get(super::script_ui::script_get))
        .route("/agents/{name}/script/{action}", post(super::script_ui::script_post))
        .route("/agents/{name}/delete", post(delete_agent))
        .route("/apps", get(super::apps_ui::apps_get))
        .route("/apps/reach", post(super::apps_ui::reach))
        .route("/apps/on", post(super::apps_ui::on))
        .route("/apps/check", post(super::apps_ui::check))
        .route("/apps/add", post(super::apps_ui::add))
        .route("/apps/{name}/{action}", post(super::apps_ui::change))
        .route("/tasks", get(super::tasks_ui::tasks))
        .route("/toolbox/remove", post(super::tasks_ui::remove_tool))
        .route("/tasks/{agent}", get(super::tasks_ui::record))
        .route("/tasks/{agent}/{action}", post(super::tasks_ui::task_action))
        .route("/tasks/{agent}/export", get(super::tasks_ui::export))
        .route("/activity", get(activity))
        .route("/activity/read", post(mark_read))
        .route("/activity/{seq}", get(activity_item))
        .route("/activity/{seq}/continue", post(run_ui::continue_conversation))
        .route("/approvals/{seq}/{decision}", post(approval_action))
        .route("/approvals/{seq}/check", post(super::check_ui::check))
        .route("/approvals/{seq}/check/stop", post(super::check_ui::stop))
        .route("/waiting/{kind}/{key}/{decision}", post(waiting_ui::waiting_action))
        .route("/receipts/{id}", get(files_ui::receipt_page))
        .route("/receipts/{id}/export", get(files_ui::receipt_export))
        .route("/static/app.css", get(|| async { asset("text/css; charset=utf-8", CSS) }))
        .route("/static/app.js", get(|| async { asset("text/javascript; charset=utf-8", JS) }))
        .route("/static/theme.js", get(|| async { asset("text/javascript; charset=utf-8", THEME_JS) }))
        .route("/static/icon.svg", get(|| async { asset("image/svg+xml", ICON) }))
        .route("/static/icon.png", get(|| async { kept("image/png", ICON_PNG) }))
        .route("/static/fonts/BricolageGrotesque.ttf", get(|| async { kept("font/ttf", FONT_TEXT) }))
        .route("/static/fonts/JetBrainsMono.ttf", get(|| async { kept("font/ttf", FONT_MONO) }))
        .route(
            "/static/fonts/OFL-BricolageGrotesque.txt",
            get(|| async { asset("text/plain; charset=utf-8", FONT_TEXT_LICENSE) }),
        )
        .route(
            "/static/fonts/OFL-JetBrainsMono.txt",
            get(|| async { asset("text/plain; charset=utf-8", FONT_MONO_LICENSE) }),
        )
}

fn asset(content_type: &'static str, body: &'static str) -> Response {
    ([(header::CONTENT_TYPE, content_type), (header::CACHE_CONTROL, "no-cache")], body).into_response()
}

/// A font or a picture changes only with a new Klopf, so the browser may keep it for a day.
fn kept(content_type: &'static str, body: &'static [u8]) -> Response {
    ([(header::CONTENT_TYPE, content_type), (header::CACHE_CONTROL, "max-age=86400")], body).into_response()
}

// ---------- rendering ----------

pub(crate) fn render(shared: &Shared, page: anyhow::Result<Page>) -> Response {
    let result = page.and_then(|p| {
        let status = read_status(shared)?;
        let side = if p.side {
            let current =
                if p.nav.advanced() { super::side::Current::Advanced } else { super::side::Current::of(&p.url) };
            Some(super::side::side_list(shared, &status, &current)?)
        } else {
            None
        };
        Ok((status, p, side))
    });
    match result {
        Ok((status, page, side)) => Html(layout(&status, shared.token(), &page, side.as_deref())).into_response(),
        Err(e) => {
            tracing::error!("page: {e:#}");
            (StatusCode::INTERNAL_SERVER_ERROR, Html(format!("<p>{}</p>", esc(text::INTERNAL)))).into_response()
        }
    }
}

pub(super) fn token_ok(shared: &Shared, fields: &HashMap<String, String>) -> bool {
    fields.get("token").is_some_and(|t| shared.token_matches(t))
}

pub(super) fn stale() -> Response {
    (StatusCode::FORBIDDEN, Html(format!("<!doctype html><meta charset=\"utf-8\"><p>{}</p>", esc(text::STALE_PAGE))))
        .into_response()
}

pub(crate) fn date(timestamp: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(timestamp)
        .map(|t| t.with_timezone(&chrono::Local).format("%-d %B %Y").to_string())
        .unwrap_or_default()
}

pub(super) fn ago(timestamp: &str) -> String {
    let secs = chrono::DateTime::parse_from_rfc3339(timestamp)
        .map(|t| chrono::Utc::now().signed_duration_since(t).num_seconds().max(0))
        .unwrap_or(0);
    text::ago(secs)
}

// ---------- first run ----------

fn setup_page(token: &str, next: &str, error: Option<&str>, typed: Option<(&str, &str)>) -> Page {
    let (name, label) =
        typed.map_or((String::new(), settings::default_device_label()), |(n, l)| (n.to_owned(), l.to_owned()));
    let error = error.map(|e| feedback(e, false)).unwrap_or_default();
    Page {
        nav: Nav::None,
        kind: "setup",
        url: next.to_owned(),
        live: None,
        side: false,
        body: format!(
            r#"<section class="card setup">
<h1>{title}</h1>
<form method="post" action="/setup">
<input type="hidden" name="token" value="{token}">
<input type="hidden" name="next" value="{next}">
<label for="name">{q_name}</label>
<input id="name" name="name" value="{name}" maxlength="64" required autofocus autocomplete="name">
<label for="device_label">{q_device}</label>
<input id="device_label" name="device_label" value="{label}" maxlength="64">
<button>{start}</button>
{error}
</form>
</section>"#,
            title = esc(text::SETUP_TITLE),
            token = esc(token),
            next = esc(next),
            q_name = esc(text::SETUP_NAME),
            q_device = esc(text::SETUP_DEVICE),
            name = esc(&name),
            label = esc(&label),
            start = esc(text::SETUP_START),
        ),
    }
}

async fn setup(State(shared): State<Arc<Shared>>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or("");
    // The first start asks one question per page and stores nothing before the second.
    if get("step") == "name" {
        let name = get("name").trim();
        let page = if name.is_empty() {
            let missing = settings::Invalid::NameMissing.to_string();
            super::klopf_ui::first_start(shared.token(), None, Some(&missing), None)
        } else if name.chars().count() > 64 {
            let long = settings::Invalid::NameTooLong.to_string();
            super::klopf_ui::first_start(shared.token(), None, Some(&long), None)
        } else {
            super::klopf_ui::first_start(shared.token(), Some(name), None, None)
        };
        return render(&shared, Ok(page));
    }
    let next = match get("next") {
        "/i" => "/i",
        "/c" => "/c",
        _ => "/",
    };
    let update = SettingsUpdate {
        name: Some(get("name").to_owned()),
        device_label: Some(get("device_label").to_owned()),
        ..Default::default()
    };
    match settings::apply(&shared, update) {
        Ok(Ok(_)) if next == "/" => {
            let set_up = Some((get("name").trim().to_owned(), get("device_label").trim().to_owned()));
            let klopf = super::klopf_ui::View { set_up, ..Default::default() };
            render(&shared, home_page(&shared, HomeView { klopf, ..Default::default() }))
        }
        Ok(Ok(_)) => render(&shared, Ok(landing_for(&shared, next).await)),
        Ok(Err(invalid)) if next == "/" => {
            // A name that does not fit asks the first question again.
            let name = (invalid == settings::Invalid::LabelTooLong).then(|| get("name"));
            let page = super::klopf_ui::first_start(
                shared.token(),
                name,
                Some(&invalid.to_string()),
                Some(get("device_label")),
            );
            render(&shared, Ok(page))
        }
        Ok(Err(invalid)) => {
            let typed = Some((get("name"), get("device_label")));
            render(&shared, Ok(setup_page(shared.token(), next, Some(&invalid.to_string()), typed)))
        }
        Err(e) => render(&shared, Err(e)),
    }
}

// ---------- home ----------

/// The sentence after "Link", whether it is good news, and the contact (ID, name) to go on with.
type LinkFeedback = (String, bool, Option<(String, String)>);

/// Klopf's conversation, at `/`: what belongs to no contact (SPEC-UI 07).
#[derive(Default)]
struct HomeView {
    /// The answer to a decision made from elsewhere, such as Resume.
    approval: Option<(String, bool)>,
    /// What Klopf's conversation shows beyond its stream.
    klopf: super::klopf_ui::View,
    /// The person asked something or pressed a button of a card: the page stands there.
    after_turn: bool,
}

/// "This computer" under Advanced, at `/advanced`: invites, a link to paste, the address and
/// the notices.
#[derive(Default)]
struct ComputerView {
    invite: Option<Invite>,
    link: Option<LinkFeedback>,
    invite_only_saved: bool,
    notify_waiting_saved: bool,
    /// The device whose invite needs a PIN: the field shows under the link answer.
    pin_for: Option<String>,
    /// "Check again" was clicked: the programs that write were asked just now.
    writers_checked: bool,
    /// The answer to "Save" under "Your name", and on an error the names as typed.
    names: Option<NamesAnswer>,
}

/// What "Save" under "Your name" says, whether it went well, and the names as typed if not.
type NamesAnswer = ((String, bool), Option<(String, String)>);

/// Klopf's conversation after one of its buttons.
pub(super) fn home_with_klopf(shared: &Shared, klopf: super::klopf_ui::View) -> anyhow::Result<Page> {
    home_page(shared, HomeView { klopf, ..Default::default() })
}

/// Klopf's conversation with an answer at its top.
pub(super) fn home_with_notice(shared: &Shared, notice: (String, bool)) -> anyhow::Result<Page> {
    home_page(shared, HomeView { approval: Some(notice), ..Default::default() })
}

/// "This computer" with an answer under "Got a link?", and the PIN field for `pin_for`.
pub(super) fn computer_with_link(
    shared: &Shared,
    answer: LinkFeedback,
    pin_for: Option<String>,
) -> anyhow::Result<Page> {
    computer_page(shared, ComputerView { link: Some(answer), pin_for, ..Default::default() })
}

/// Klopf's conversation after a question of the person, at its answer.
pub(super) fn home_after_turn(shared: &Shared) -> anyhow::Result<Page> {
    home_page(shared, HomeView { after_turn: true, ..Default::default() })
}

async fn home(State(shared): State<Arc<Shared>>, headers: HeaderMap) -> Response {
    // Opened by the person, not followed by the script: they are back from a full view that
    // they opened from a card.
    if !headers.contains_key("x-klopf-live") {
        shared.chat.came_back();
    }
    render(&shared, home_page(&shared, HomeView::default()))
}

async fn computer(State(shared): State<Arc<Shared>>) -> Response {
    // Opening the page is opening the card "Programs that can write for you".
    if linking::is_set_up(&shared).unwrap_or(false) {
        writers::ask_if_due(&shared);
    }
    render(&shared, computer_page(&shared, ComputerView::default()))
}

/// How long Home says "You are linked with …" after an invite was used.
const RECENT_INVITE_MINUTES: i64 = 10;

/// `/people`: on a phone the side list is a page of its own. On a wide screen it stands beside
/// Klopf's conversation, as on `/`.
async fn people(State(shared): State<Arc<Shared>>) -> Response {
    let page = home_page(&shared, HomeView::default())
        .map(|p| if p.side { Page { kind: "people", url: "/people".into(), ..p } } else { p });
    render(&shared, page)
}

fn home_page(shared: &Shared, view: HomeView) -> anyhow::Result<Page> {
    let rev = shared.rev();
    if !linking::is_set_up(shared)? {
        return Ok(super::klopf_ui::first_start(shared.token(), None, None, None));
    }
    let notice = view
        .approval
        .as_ref()
        .map(|(m, ok)| format!(r#"<div class="notice-line">{}</div>"#, feedback(m, *ok)))
        .unwrap_or_default();
    let asked = super::chat_ui::asked(shared)?;
    let place = if view.after_turn && !asked.turns.is_empty() { "#last" } else { view.klopf.place() };
    Ok(Page {
        nav: Nav::None,
        kind: "home",
        url: format!("/{place}"),
        live: asked.live.then_some(rev),
        side: true,
        body: format!("{notice}{}", super::klopf_ui::conversation(shared, &view.klopf, &asked)?),
    })
}

fn computer_page(shared: &Shared, view: ComputerView) -> anyhow::Result<Page> {
    let rev = shared.rev();
    if !linking::is_set_up(shared)? {
        return Ok(super::klopf_ui::first_start(shared.token(), None, None, None));
    }
    let token = shared.token();
    let id = shared.id();

    // Invites used in the last minutes: who is linked now. The live reload shows this on
    // the inviter's Home page while it still shows the invite.
    let since = (chrono::Utc::now() - chrono::Duration::minutes(RECENT_INVITE_MINUTES))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let used = shared.store.invites_used_since(&since)?;
    let mut linked_news = String::new();
    for (_, device_id) in &used {
        if let Some(c) = shared.store.contact(device_id)?.filter(|c| c.state == ContactState::Accepted) {
            let name = c.display_name();
            linked_news.push_str(&format!(
                r#"{}<p><a class="button" href="/contacts/{}">{}</a></p>"#,
                feedback(&text::linked_with(&name), true),
                esc(&c.device_id),
                esc(&text::choose_what_they_see(&name)),
            ));
        }
    }
    // The invite itself only comes with the answer to Create invite. A live reload keeps it
    // (`data-keep`) until the reloaded page names it as used.
    let invite = match &view.invite {
        Some(i) => format!(
            r#"<div id="invite-lines" data-keep data-invite="{key}">{link}{line}{pin}<p class="hint">{valid}<br>{send}</p></div>"#,
            key = esc(&i.key),
            link = copy_line(text::INVITE_LINK_LABEL, &i.url),
            line = copy_line(text::INVITE_TEXT_LABEL, &i.text),
            pin = i
                .pin
                .as_deref()
                .map(|p| format!(
                    r#"<p class="pin" role="status"><strong>{}</strong></p>"#,
                    esc(&text::invite_pin(&crate::proto::pin::spaced(p)))
                ))
                .unwrap_or_default(),
            valid = esc(text::INVITE_VALID),
            send = esc(text::INVITE_SEND),
        ),
        None => format!(
            r#"<div id="invite-lines" data-keep data-used="{}"></div>"#,
            esc(&used.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(" "))
        ),
    };
    let invite = if view.invite.as_ref().is_some_and(|i| used.iter().any(|(k, _)| *k == i.key)) {
        String::new()
    } else {
        invite
    };
    let link_answer = match &view.link {
        Some((message, ok, contact)) => {
            let next = contact
                .as_ref()
                .map(|(id, name)| {
                    format!(
                        r#"<p><a class="button" href="/contacts/{}">{}</a></p>"#,
                        esc(id),
                        esc(&text::choose_what_they_see(name))
                    )
                })
                .unwrap_or_default();
            let field = view.pin_for.as_deref().map(|id| waiting_ui::pin_form(token, id, "home")).unwrap_or_default();
            format!("{}{field}{next}", feedback(message, *ok))
        }
        // A knock whose invite waits for the PIN, also after a reload.
        None => shared
            .store
            .contacts()?
            .iter()
            .filter(|c| c.state == ContactState::PendingOut && shared.pins.needed(&c.device_id))
            .map(|c| {
                format!("{}{}", feedback(text::PIN_NEEDED, true), waiting_ui::pin_form(token, &c.device_id, "home"))
            })
            .collect(),
    };
    let current = settings::read(shared)?;
    let invite_only = current.invite_only;
    let saved = if view.invite_only_saved { feedback(text::SAVED, true) } else { String::new() };
    let notices_card = notices_card(token, &current, view.notify_waiting_saved);
    let names_card = profile_card(shared, token, &current, view.names.as_ref());
    let writers_card = writers_card(shared, token, view.writers_checked);
    let no_contacts = if shared.store.count_contacts(ContactState::Accepted)? == 0 {
        format!(r#"<p class="empty">{}</p>"#, esc(text::NO_CONTACTS_YET))
    } else {
        String::new()
    };

    let runs_lines = run_ui::home_lines(shared)?;

    // The plain forms stand open while they hold an answer: an invite, who used it, a PIN asked for.
    let plain_open = view.invite.is_some() || !linked_news.is_empty() || !link_answer.is_empty();
    let create_buttons = format!(
        r#"<div class="actions">{}{}</div>"#,
        button_form("/invite", token, text::INVITE_CREATE, "", &[]),
        button_form("/invite", token, text::INVITE_CREATE_PIN, "secondary", &[("pin", "1")])
    );
    Ok(Page {
        nav: Nav::Computer,
        kind: "computer",
        url: "/advanced".into(),
        live: Some(rev),
        side: true,
        body: format!(
            r#"{runs_lines}<section class="card" id="link-new-card">
<h2>{new_title}</h2>
<p class="lead">{new_lead}</p>
<div class="actions"><a class="button" href="/link">{new_go}</a></div>
<details class="fold-in" id="link-plain"{plain_open}><summary>{plain}</summary>
<div id="invite-card"><h3>{invite_title}</h3>
<p class="hint">{invite_lead}</p>
{create}
{invite}
<div id="linked-news">{linked_news}</div></div>
<div id="link-card"><h3>{link_title}</h3>
{link_form}
<div id="link-answer" data-keep>{link_answer}</div></div>
</details>
</section>
<section class="card" id="address-card">
<h2>{address_title}</h2>
{address_link}{address_text}
<p class="hint">{knock}<br>{decide}</p>
{invite_only_form}
</section>
{names_card}
{notices_card}
{writers_card}
{no_contacts}"#,
            new_title = esc(text::LINK_NEW),
            new_lead = esc(text::LINK_CARD_LEAD),
            new_go = esc(text::LINK_CARD_GO),
            plain = esc(text::LINK_CARD_PLAIN),
            plain_open = if plain_open { " open" } else { "" },
            invite_title = esc(text::INVITE_TITLE),
            invite_lead = esc(text::INVITE_LEAD),
            create = create_buttons,
            link_title = esc(text::LINK_TITLE),
            link_form = paste_form(token),
            address_title = esc(text::ADDRESS_TITLE),
            address_link = copy_line(text::ADDRESS_LINK_LABEL, &address_link(id)),
            address_text = copy_line(text::ADDRESS_TEXT_LABEL, &address_text(id)),
            knock = esc(text::ADDRESS_KNOCK),
            decide = esc(text::ADDRESS_DECIDE),
            invite_only_form = form(
                "/settings/invite-only",
                token,
                &format!(
                    r#"<label class="check"><input type="checkbox" name="invite_only" value="1"{checked} data-autosubmit> {label}</label> <button class="small nojs">{save}</button>{saved}"#,
                    checked = if invite_only { " checked" } else { "" },
                    label = esc(text::INVITE_ONLY),
                    save = esc(text::SAVE),
                )
            ),
        ),
    })
}

/// Allow once or Decline, from the card on Home.
async fn approval_action(
    State(shared): State<Arc<Shared>>,
    Path((seq, decision)): Path<(i64, String)>,
    Form(f): Fields,
) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let allow = match decision.as_str() {
        "allow" => true,
        "decline" => false,
        _ => return render(&shared, home_page(&shared, HomeView::default())),
    };
    let choice = crate::daemon::approvals::Choice {
        changes: f.get("changes").and_then(|c| crate::daemon::approvals::Changes::parse(c)),
        looks: allow && f.contains_key("looks"),
    };
    // From a conversation: the answer is that conversation, with the label of the button
    // and Klopf's sentence in place of the replies.
    if let Some(back) = f.get("back").and_then(|b| b.strip_prefix("/contacts/")) {
        let contact = back.to_owned();
        let label = f.get("label").cloned().unwrap_or_default();
        let page = (|| -> anyhow::Result<Page> {
            let c = shared.store.contact(&contact)?;
            let done = super::receipts::decide_one(&shared, seq, allow, choice)?;
            let sentence = match (&done, &c) {
                (Ok(Some(d)), Some(c)) => super::conversation::confirmation(c, d),
                (Ok(_), _) => text::NO_SUCH_APPROVAL.to_owned(),
                (Err(e), _) => e.to_string(),
            };
            super::conversation::page(
                &shared,
                &contact,
                super::conversation::View { done: Some((label, sentence)), ..Default::default() },
            )
        })();
        return render(&shared, page);
    }
    let page = super::receipts::decide_one(&shared, seq, allow, choice).and_then(|done| {
        let notice = match done {
            Ok(Some(d)) => (d.sentence(), true),
            Ok(None) => (text::NO_SUCH_APPROVAL.to_owned(), false),
            Err(e) => (e.to_string(), false),
        };
        home_page(&shared, HomeView { approval: Some(notice), ..Default::default() })
    });
    render(&shared, page)
}

fn paste_form(token: &str) -> String {
    form(
        "/link",
        token,
        &format!(
            r#"<label for="target">{label}</label><div class="inline"><input id="target" name="target" autocomplete="off" spellcheck="false" required> <button>{button}</button></div>"#,
            label = esc(text::LINK_INPUT),
            button = esc(text::LINK_BUTTON),
        ),
    )
}

async fn invite(State(shared): State<Arc<Shared>>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let with_pin = f.get("pin").map(String::as_str) == Some("1");
    let page = linking::create_invite(&shared, with_pin)
        .and_then(|invite| computer_page(&shared, ComputerView { invite: Some(invite), ..Default::default() }));
    render(&shared, page)
}

async fn link(State(shared): State<Arc<Shared>>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let target = f.get("target").map(String::as_str).unwrap_or("");
    let answer = link_sentence(&shared, target).await;
    // An invite that needs a PIN: the field shows under the answer.
    let pin_for = parse_target(target)
        .map(|t| t.device.to_string())
        .filter(|id| answer.0 == text::PIN_NEEDED && shared.pins.needed(id));
    render(&shared, computer_page(&shared, ComputerView { link: Some(answer), pin_for, ..Default::default() }))
}

/// The sentence for a link attempt: one of the four from the spec, or why it could not start.
async fn link_sentence(shared: &Arc<Shared>, target: &str) -> LinkFeedback {
    let Some(target) = parse_target(target) else {
        return (text::NOT_A_LINK.into(), false, None);
    };
    match linking::link(shared, target).await {
        Ok(r) => {
            let name = r.contact.as_ref().map(Contact::display_name).unwrap_or_default();
            let id = r.contact.as_ref().map(|c| c.device_id.clone()).unwrap_or_default();
            match r.outcome {
                LinkOutcome::Linked => (text::linked_with(&name), true, Some((id, name))),
                LinkOutcome::Knocked => (text::KNOCKED.into(), true, None),
                LinkOutcome::InviteRefused => (text::INVITE_REFUSED.into(), false, None),
                LinkOutcome::Declined => (text::DECLINED.into(), false, None),
                LinkOutcome::PinNeeded => (text::PIN_NEEDED.into(), true, None),
            }
        }
        Err(LinkError::Internal(e)) => {
            tracing::error!("link: {e:#}");
            (text::INTERNAL.into(), false, None)
        }
        Err(LinkError::NotSetUp) => (text::SETUP_FIRST.into(), false, None),
        Err(e) => (e.to_string(), false, None),
    }
}

/// The card "Notices" on Home: the switch "Tell me when something waits for me", or the
/// sentence that this system has none.
/// The card "Your profile": the picture, which changes with a click, and the person's name and
/// this computer's, as contacts see them.
fn profile_card(shared: &Shared, token: &str, current: &settings::Settings, answer: Option<&NamesAnswer>) -> String {
    let (name, device) = match answer.and_then(|(_, typed)| typed.as_ref()) {
        Some((n, d)) => (n.clone(), d.clone()),
        None => (current.name.clone().unwrap_or_default(), current.device_label.clone().unwrap_or_default()),
    };
    let said = answer.map(|((m, ok), _)| feedback(m, *ok)).unwrap_or_default();
    let version = shared.store.setting(crate::store::keys::CARD_VERSION).ok().flatten().unwrap_or_default();
    let has_picture = current.picture;
    let picture = if has_picture {
        format!(r#"<img class="avatar__img" src="/pictures/me?v={}" alt="">"#, esc(&version))
    } else {
        String::new()
    };
    let remove = if has_picture {
        form(
            "/settings/picture",
            token,
            &format!(
                r#"<input type="hidden" name="remove" value="1"><button class="linklike small">{}</button>"#,
                esc(text::PICTURE_REMOVE)
            ),
        )
    } else {
        String::new()
    };
    let picture_form = format!(
        r#"<div class="profile__picture">{form}{remove}</div>"#,
        form = form(
            "/settings/picture",
            token,
            &format!(
                r#"<input type="hidden" name="picture" value=""><label class="profile__face" for="picture-file" title="{change}"><span class="avatar avatar--xl" aria-hidden="true">{initial}{picture}</span><span class="profile__change">{change}</span></label><input class="profile__file" id="picture-file" type="file" accept="image/png,image/jpeg,image/webp,image/*" data-picture data-max="{max}" data-too-large="{too_large}">"#,
                change = esc(text::PICTURE_CHANGE),
                initial = esc(&super::side::initial(&name)),
                max = crate::daemon::picture::MAX_BYTES,
                too_large = esc(text::PICTURE_BROWSER_TOO_LARGE),
            ),
        ),
    );
    format!(
        r#"<section class="card" id="profile-card"><h2>{title}</h2><div class="profile">{picture_form}{names_form}</div>{said}<p class="hint">{lead}</p></section>"#,
        title = esc(text::PROFILE_TITLE),
        lead = esc(text::NAMES_LEAD),
        names_form = form(
            "/settings/names",
            token,
            &format!(
                r#"<div class="names"><label for="own-name">{q_name}</label><input id="own-name" name="name" value="{name}" maxlength="64" required autocomplete="name"><label for="own-device">{q_device}</label><input id="own-device" name="device_label" value="{device}" maxlength="64"></div><div class="actions"><button>{save}</button></div>"#,
                q_name = esc(text::SETUP_YOUR_NAME),
                q_device = esc(text::SETUP_THIS_COMPUTER),
                name = esc(&name),
                device = esc(&device),
                save = esc(text::SAVE),
            ),
        ),
    )
}

/// "Save" under "Your name".
async fn set_names(State(shared): State<Arc<Shared>>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let get = |k: &str| f.get(k).map(|v| v.trim().to_owned()).unwrap_or_default();
    let (name, device) = (get("name"), get("device_label"));
    let page = (|| {
        let before = settings::read(&shared)?;
        let update =
            SettingsUpdate { name: Some(name.clone()), device_label: Some(device.clone()), ..Default::default() };
        let answer = match settings::apply(&shared, update)? {
            Err(e) => ((e.to_string(), false), Some((name, device))),
            Ok(after) if after.name == before.name && after.device_label == before.device_label => {
                ((text::NAME_UNCHANGED.to_owned(), true), None)
            }
            Ok(_) => {
                let linked = shared.store.count_contacts(ContactState::Accepted)?;
                ((text::names_saved(linked).to_owned(), true), None)
            }
        };
        computer_page(&shared, ComputerView { names: Some(answer), ..Default::default() })
    })();
    render(&shared, page)
}

/// The picture under "Your profile": a new one from the browser, which made it small, or
/// "Remove the picture".
async fn set_picture(State(shared): State<Arc<Shared>>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    use crate::daemon::picture;
    let page = (|| {
        let answer = if f.contains_key("remove") {
            picture::set_own(&shared, None)?.map(|_| text::PICTURE_REMOVED)
        } else {
            let b64 = f.get("picture").map(|v| v.trim()).unwrap_or_default();
            let b64 = b64.split_once(',').map_or(b64, |(_, data)| data);
            match data_encoding::BASE64.decode(b64.as_bytes()) {
                Ok(bytes) => picture::set_own(&shared, Some(&bytes))?.map(|_| text::PICTURE_SAVED),
                Err(_) => Err(picture::Invalid::NotAPicture),
            }
        };
        let answer = match answer {
            Ok(said) => ((said.to_owned(), true), None),
            Err(e) => ((e.to_string(), false), None),
        };
        computer_page(&shared, ComputerView { names: Some(answer), ..Default::default() })
    })();
    render(&shared, page)
}

/// The own picture, for the page "This computer".
async fn own_picture(State(shared): State<Arc<Shared>>) -> Response {
    picture_response(crate::daemon::picture::own(&shared))
}

/// The picture an agent proposes, for Klopf's question.
async fn proposed_picture(State(shared): State<Arc<Shared>>) -> Response {
    let found = crate::daemon::picture::proposal(&shared).map(|p| {
        p.and_then(|p| p.picture).and_then(|b| crate::daemon::picture::check(&b).ok().map(|k| (b, k.to_owned())))
    });
    picture_response(found)
}

/// A contact's picture, for its avatar.
async fn contact_picture(State(shared): State<Arc<Shared>>, Path(id): Path<String>) -> Response {
    picture_response(shared.store.contact_picture(&id))
}

fn picture_response(found: anyhow::Result<Option<(Vec<u8>, String)>>) -> Response {
    use axum::http::{StatusCode, header};
    match found {
        Ok(Some((bytes, kind))) => {
            ([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, "private, max-age=86400".to_owned())], bytes)
                .into_response()
        }
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(e) => {
            tracing::error!("reading a picture: {e:#}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn notices_card(token: &str, current: &settings::Settings, saved: bool) -> String {
    let body = if current.notices {
        form(
            "/settings/notify-waiting",
            token,
            &format!(
                r#"<label class="check"><input type="checkbox" name="notify_waiting" value="1"{checked} data-autosubmit> {label}</label> <button class="small nojs">{save}</button>{saved}"#,
                checked = if current.notify_waiting { " checked" } else { "" },
                label = esc(text::NOTIFY_WAITING),
                save = esc(text::SAVE),
                saved = if saved { feedback(text::SAVED, true) } else { String::new() },
            ),
        )
    } else {
        format!(r#"<p class="hint">{}</p>"#, esc(text::NOTICES_NOT_AVAILABLE))
    };
    format!(r#"<section class="card" id="notices-card"><h2>{}</h2>{body}</section>"#, esc(text::NOTICES_TITLE))
}

/// The card "Programs that can write for you": each program Klopf knows, whether it is
/// found, and what a found one said when Klopf asked it.
fn writers_card(shared: &Shared, token: &str, checked: bool) -> String {
    use writers::{Said, State};
    let mut paths = String::new();
    let rows: String = writers::states(shared)
        .into_iter()
        .map(|(program, state)| {
            let (class, label, sentence) = match &state {
                State::NotFound => ("waiting", text::WRITER_NOT_FOUND, String::new()),
                State::Asking(_) => ("done", text::WRITER_FOUND, text::WRITER_ASKING.to_owned()),
                State::Said(_, said) => match said {
                    Said::LoggedIn => ("done", text::WRITER_FOUND, text::WRITER_LOGGED_IN.to_owned()),
                    Said::NotLoggedIn => ("done", text::WRITER_FOUND, text::WRITER_NOT_LOGGED_IN.to_owned()),
                    Said::NoAnswer => ("done", text::WRITER_FOUND, text::WRITER_NO_ANSWER.to_owned()),
                    Said::TooOld(version) => (
                        "bad",
                        text::WRITER_TOO_OLD,
                        text::writer_too_old(program.shown(), version, writers::OPENCODE_FROM),
                    ),
                    Said::NoVersion => ("bad", text::WRITER_NOT_USED, text::WRITER_NO_VERSION.to_owned()),
                },
            };
            if let State::Asking(path) | State::Said(path, _) = &state {
                paths.push_str(&format!(
                    r#"<li>{}: <code>{}</code></li>"#,
                    esc(program.shown()),
                    esc(&path.to_string_lossy())
                ));
            }
            let sentence = if sentence.is_empty() {
                String::new()
            } else {
                format!(r#"<span class="line muted">{}</span>"#, esc(&sentence))
            };
            // Found, and one nobody has run with Klopf's switches: the row says so.
            // One Klopf does not use is not offered at all.
            let used = !matches!(state, State::NotFound | State::Said(_, Said::TooOld(_) | Said::NoVersion));
            let sentence = if !program.checked() && used {
                format!(r#"{sentence}<span class="line muted">{}</span>"#, esc(text::WRITER_UNTESTED))
            } else {
                sentence
            };
            format!(
                r#"<li class="row writer" data-program="{command}"><span class="rowtext"><span class="line"><strong>{shown}</strong></span>{sentence}</span><span class="state {class}">{label}</span></li>"#,
                command = esc(program.command()),
                shown = esc(program.shown()),
                label = esc(label),
            )
        })
        .collect();
    let paths = if paths.is_empty() { paths } else { format!(r#"<ul class="plain">{paths}</ul>"#) };
    format!(
        r#"<section class="card" id="writers-card"><h2>{title}</h2><p class="lead">{lead}</p><ul class="rows">{rows}</ul>{check}{checked}<details class="fold-in" id="writers-where"><summary>{where_}</summary>{paths}<p class="hint">{how}<br>{later} <code>klopf service install</code> {later_end}</p></details></section>"#,
        where_ = esc(text::WRITERS_WHERE),
        title = esc(text::WRITERS_TITLE),
        lead = esc(text::WRITERS_LEAD),
        check = button_form("/advanced/programs/check", token, text::WRITERS_CHECK, "secondary small", &[]),
        checked = if checked { feedback(text::WRITERS_CHECKED, true) } else { String::new() },
        how = esc(text::WRITERS_HOW),
        later = esc(text::WRITERS_INSTALLED_LATER.0),
        later_end = esc(text::WRITERS_INSTALLED_LATER.1),
    )
}

/// "Check again": asks the programs that write now, and answers with the page.
async fn check_writers(State(shared): State<Arc<Shared>>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    writers::ask(&shared).await;
    render(&shared, computer_page(&shared, ComputerView { writers_checked: true, ..Default::default() }))
}

async fn notify_waiting(State(shared): State<Arc<Shared>>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let update = SettingsUpdate { notify_waiting: Some(f.contains_key("notify_waiting")), ..Default::default() };
    let page = settings::apply(&shared, update)
        .and_then(|_| computer_page(&shared, ComputerView { notify_waiting_saved: true, ..Default::default() }));
    render(&shared, page)
}

async fn invite_only(State(shared): State<Arc<Shared>>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let update = SettingsUpdate { invite_only: Some(f.contains_key("invite_only")), ..Default::default() };
    let page = settings::apply(&shared, update)
        .and_then(|_| computer_page(&shared, ComputerView { invite_only_saved: true, ..Default::default() }));
    render(&shared, page)
}

/// The card "Limit" on the Agents page (SPEC-TASKS, "The limit").
fn limit_card(
    shared: &Shared,
    token: &str,
    answer: Option<&((String, bool), Option<String>)>,
) -> anyhow::Result<String> {
    let value = match answer {
        Some((_, Some(typed))) => typed.clone(),
        _ => shared.store.limit()?.to_string(),
    };
    let open = if answer.is_some() { " open" } else { "" };
    let answer = answer.map(|((m, ok), _)| feedback(m, *ok)).unwrap_or_default();
    Ok(format!(
        r#"<details class="card fold" id="limit-card"{open}><summary><h2>{title}</h2><span class="visibility">{line}</span></summary>
{form}
{answer}
</details>"#,
        line = esc(&text::limit_an_hour(&value)),
        title = esc(text::LIMIT_TITLE),
        form = form(
            "/settings/limit",
            token,
            &format!(
                r#"<label for="limit">{label}</label>
<div class="inline"><input id="limit" name="limit" value="{value}" inputmode="numeric" required aria-describedby="limit-hint"> <button>{save}</button></div>
<p class="hint" id="limit-hint">{hint}</p>"#,
                label = esc(text::LIMIT_LABEL),
                value = esc(&value),
                save = esc(text::SAVE),
                hint = esc(text::LIMIT_HINT),
            )
        ),
    ))
}

/// `POST /settings/limit` from the Agents page.
async fn set_limit(State(shared): State<Arc<Shared>>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let typed = f.get("limit").map(|v| v.trim().to_owned()).unwrap_or_default();
    let page = (|| {
        let answer = match typed.parse::<u32>() {
            Ok(to) => {
                let from = shared.store.limit()?;
                match settings::apply(&shared, SettingsUpdate { limit: Some(to), ..Default::default() })? {
                    Ok(_) if from == to => ((text::limit_unchanged(to), true), None),
                    Ok(_) => ((text::limit_changed(from, to), true), None),
                    Err(e) => ((e.to_string(), false), Some(typed.clone())),
                }
            }
            Err(_) => ((settings::Invalid::LimitInvalid.to_string(), false), Some(typed.clone())),
        };
        agents_page(&shared, AgentsView { limit: Some(answer), ..Default::default() })
    })();
    render(&shared, page)
}

// ---------- landing ----------

async fn landing(State(shared): State<Arc<Shared>>, uri: axum::http::Uri) -> Response {
    let path = if uri.path() == "/c" { "/c" } else { "/i" };
    let page = match linking::is_set_up(&shared) {
        Ok(true) => Ok(landing_for(&shared, path).await),
        Ok(false) => Ok(setup_page(shared.token(), path, None, None)),
        Err(e) => Err(e),
    };
    render(&shared, page)
}

/// The landing page, with the other daemons running on this computer.
async fn landing_for(shared: &Arc<Shared>, path: &str) -> Page {
    // Checking the other daemons' ports may wait a moment for each.
    let others = {
        let shared = shared.clone();
        tokio::task::spawn_blocking(move || running::others(&shared)).await.unwrap_or_default()
    };
    landing_page(shared.token(), path, &shared.id().to_string(), &others)
}

/// The landing page renders only a shell: the link's fragment never reaches the server,
/// so the script reads it and fills in the question.
fn landing_page(token: &str, path: &str, own_id: &str, others: &[running::Running]) -> Page {
    let buttons: String = others
        .iter()
        .map(|r| {
            format!(r#"<a class="button secondary" data-port="{}">{}</a> "#, r.port, esc(&text::open_with(&r.label())))
        })
        .collect();
    Page {
        nav: Nav::None,
        kind: "landing",
        url: path.to_owned(),
        live: None,
        side: true,
        body: format!(
            r#"<section class="card" id="landing" data-question="{q}" data-invite="{inv}" data-address="{addr}" data-working="{working}" data-choose="{choose}" data-error="{error}">
<h1>{title}</h1>
<div id="landing-ok" hidden>
<p id="landing-q" class="big"></p>
<p id="landing-note"></p>
<div class="actions" id="landing-actions"><button id="landing-confirm">{confirm}</button> <a class="button secondary" href="/">{cancel}</a></div>
<div id="landing-result"></div>
<div id="landing-others" data-own="{own_id}" data-own-invite="{own_invite}" data-own-address="{own_address}" data-pick="{pick}" data-not-you="{not_you}" data-send="{send}" hidden>
<p id="landing-others-q"></p>
<div class="actions">{buttons}</div>
</div>
</div>
<div id="landing-bad" hidden>
<p>{incomplete}</p>
{paste}
</div>
<noscript><p>{needs_script}</p></noscript>
</section>"#,
            own_id = esc(own_id),
            own_invite = esc(text::LANDING_OWN_INVITE),
            own_address = esc(text::LANDING_OWN_ADDRESS),
            pick = esc(text::LANDING_PICK_OTHER),
            not_you = esc(text::LANDING_NOT_YOU),
            send = esc(text::LANDING_SEND_IT),
            q = esc(text::LANDING_QUESTION),
            inv = esc(text::LANDING_INVITE),
            addr = esc(text::LANDING_ADDRESS),
            working = esc(text::LANDING_WORKING),
            choose = esc(&text::choose_what_they_see("{name}")),
            error = esc(text::INTERNAL),
            paste = paste_form(token),
            title = esc(text::LANDING_TITLE),
            confirm = esc(text::LANDING_CONFIRM),
            cancel = esc(text::LANDING_CANCEL),
            incomplete = esc(text::LANDING_INCOMPLETE),
            needs_script = esc(text::LANDING_NEEDS_SCRIPT),
        ),
    }
}

// ---------- contacts ----------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Knocking,
    Waiting,
    Linked,
}

#[derive(Default)]
struct ContactsView {
    notice: Option<(Section, String, bool)>,
    /// The device whose Block asks for confirmation.
    ask_block: Option<String>,
}

async fn contacts(State(shared): State<Arc<Shared>>) -> Response {
    render(&shared, contacts_page(&shared, ContactsView::default()))
}

fn contacts_page(shared: &Shared, view: ContactsView) -> anyhow::Result<Page> {
    let rev = shared.rev();
    let token = shared.token();
    let all = shared.store.contacts()?;
    let notice_for = |s: Section| match &view.notice {
        Some((section, msg, ok)) if *section == s => feedback(msg, *ok),
        _ => String::new(),
    };

    let knocking: String = all
        .iter()
        .filter(|c| c.state == ContactState::PendingIn)
        .map(|c| {
            let action = |a: &str| format!("/contacts/{}/{a}", c.device_id);
            let ask = if view.ask_block.as_deref() == Some(&c.device_id) {
                block_question(token, &action("block"), &c.display_name(), "contacts", "/contacts")
            } else {
                String::new()
            };
            format!(
                r#"<li class="row" id="c-{id}">{avatar}<div class="grow"><strong>{name}</strong> <span class="muted">{label}</span><br><span class="muted">{idline} {when}</span></div>
<div class="actions">{open}{decline}{block}</div>{ask}</li>"#,
                id = esc(&c.device_id),
                avatar = avatar(&c.display_name(), "knocking"),
                name = esc(&c.display_name()),
                label = esc(c.device_label.as_deref().unwrap_or("")),
                idline = id_line(&c.device_id),
                when = esc(&text::knocked_at_you(&ago(&c.created_at))),
                open = button_form(&action("open"), token, text::OPEN, "", &[]),
                decline = button_form(&action("decline"), token, text::DECLINE, "secondary", &[]),
                block = button_form(&action("block"), token, text::BLOCK, "secondary", &[("step", "ask"), ("page", "contacts")]),
            )
        })
        .collect();

    let waiting: String = all
        .iter()
        .filter(|c| c.state == ContactState::PendingOut)
        .map(|c| {
            format!(
                r#"<li class="row"><div class="grow">{sentence}{pin}</div><div class="actions">{cancel}</div></li>"#,
                sentence = esc(&text::you_knocked_at(&c.display_name(), &ago(&c.created_at))),
                pin = if shared.pins.needed(&c.device_id) {
                    format!(r#"<br><a href="/contacts/{}">{}</a>"#, esc(&c.device_id), esc(text::PIN_NEEDED))
                } else {
                    String::new()
                },
                cancel =
                    button_form(&format!("/contacts/{}/cancel", c.device_id), token, text::CANCEL, "secondary", &[]),
            )
        })
        .collect();

    let mut linked = String::new();
    for c in all.iter().filter(|c| c.state == ContactState::Accepted) {
        let label = c.device_label.as_deref().unwrap_or("");
        let via = text::linked_by_sentence(c.linked_via == Some(LinkedVia::Invite), &date(&c.created_at));
        let sees = capitalized(&text::sees_agents(shared.store.agents_visible_to(&c.device_id)?));
        linked.push_str(&format!(
            r#"<li class="row"><a class="rowlink" href="/contacts/{id}">{avatar}<span class="rowtext"><strong>{name}</strong>{mark} <span class="muted">{label}</span><br><span class="muted">{via}. {sees}</span></span></a><div class="actions"><a class="button secondary small" href="/contacts/{id}/advanced" aria-label="{manage_who}">{manage}</a></div></li>"#,
            manage = esc(text::MANAGE),
            manage_who = esc(&text::manage_contact(&c.display_name())),
            id = esc(&c.device_id),
            avatar = avatar_of(c, ""),
            name = esc(&c.display_name()),
            mark = if c.verified {
                format!(
                    r#" <span class="check-mark" title="{v}"><span aria-hidden="true">✓</span><span class="visually-hidden">{v}</span></span>"#,
                    v = esc(text::VERIFIED_MARK)
                )
            } else {
                String::new()
            },
            label = esc(label),
            via = esc(&via),
            sees = esc(&sees),
        ));
    }

    let section = |s: Section, title: &str, rows: &str| -> String {
        let notice = notice_for(s);
        if rows.is_empty() && notice.is_empty() {
            return String::new();
        }
        let list = if rows.is_empty() { String::new() } else { format!(r#"<ul class="rows">{rows}</ul>"#) };
        format!(r#"<section class="card"><h2>{}</h2>{notice}{list}</section>"#, esc(title))
    };
    let mut body = format!(r#"<h1 class="visually-hidden">{}</h1>"#, esc(text::CONTACTS_TITLE));
    body.push_str(&section(Section::Knocking, text::KNOCKING_TITLE, &knocking));
    body.push_str(&section(Section::Waiting, text::WAITING_TITLE, &waiting));
    body.push_str(&section(Section::Linked, text::CONTACTS_TITLE, &linked));
    if knocking.is_empty() && waiting.is_empty() && linked.is_empty() {
        body.push_str(&format!(r#"<p class="empty">{}</p>"#, esc(text::NOBODY_YET)));
    }
    Ok(Page { nav: Nav::Contacts, kind: "contacts", url: "/contacts".into(), live: Some(rev), side: true, body })
}

/// "sees 1 of your agents" as the start of a sentence.
fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn block_question(token: &str, action: &str, name: &str, page: &str, cancel_href: &str) -> String {
    format!(
        r#"<div class="ask" role="alert"><p>{q}</p><div class="actions">{yes} <a class="button secondary" href="{cancel_href}">{cancel}</a></div></div>"#,
        q = esc(&text::ask_block(name)),
        yes = button_form(action, token, text::BLOCK, "danger", &[("step", "do"), ("page", page)]),
        cancel_href = esc(cancel_href),
        cancel = esc(text::CANCEL),
    )
}

// ---------- one contact ----------

#[derive(Default)]
pub(super) struct ContactView {
    renamed: Option<(String, bool)>,
    /// The answer to Share, Save or End now, for "Folders you share".
    pub(super) shares: Option<(String, bool)>,
    /// The grant whose End now asks once.
    ask_end: Option<String>,
    /// What Refresh of "Folders … shares with you" found.
    pulled: Option<grants::Pulled>,
    ask: Option<Ask>,
    /// The own agent whose switch was just saved.
    saved: Option<String>,
    /// What the contact shows us, when the server just asked. Otherwise the script asks.
    remote: Option<Result<Vec<AgentInfo>, String>>,
    /// The PIN section's answer.
    pub(super) pin: Option<PinView>,
}

impl ContactView {
    /// The contact page with the PIN section's answer.
    pub(super) fn pin(pin: PinView) -> Self {
        ContactView { pin: Some(pin), ..Default::default() }
    }

    /// The contact page with an answer in "Folders you share".
    pub(super) fn shares(answer: (String, bool)) -> Self {
        ContactView { shares: Some(answer), ..Default::default() }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    Block,
    Remove,
}

async fn contact(
    State(shared): State<Arc<Shared>>,
    Path(id): Path<String>,
    Query(came): Query<super::chat_about::Came>,
) -> Response {
    // A card led here: the sheet shows the way back to it.
    came.keep(&shared, &id);
    // Opening the page asks the contact for the folders it shares, at most once a minute,
    // and for its agents, so that "Share a folder" does not wait for the network.
    if let Ok(Some(c)) = shared.store.contact(&id)
        && c.state == ContactState::Accepted
        && let Some(device) = parse_device_id(&c.device_id)
    {
        grants::pull_soon(&shared, device);
        crate::daemon::agents::ask_soon(&shared, device);
    }
    render(&shared, super::sheet::page(&shared, &id, Default::default()))
}

/// Everything the contact page could do before the sheet: nickname, agents, the folders
/// they share, block.
async fn contact_advanced(State(shared): State<Arc<Shared>>, Path(id): Path<String>) -> Response {
    render(&shared, contact_page(&shared, &id, ContactView::default()))
}

pub(super) fn contact_page(shared: &Shared, id: &str, view: ContactView) -> anyhow::Result<Page> {
    let rev = shared.rev();
    let token = shared.token();
    let url = format!("/contacts/{id}/advanced");
    let Some(c) = shared.store.contact(id)? else {
        return Ok(Page {
            nav: Nav::Contacts,
            kind: "contact",
            url,
            live: None,
            side: true,
            body: format!(
                r#"<section class="card"><p>{}</p><p><a href="/contacts">{}</a></p></section>"#,
                esc(text::CONTACT_GONE),
                esc(text::BACK_TO_CONTACTS)
            ),
        });
    };
    let name = c.display_name();
    let subtitle = match (&c.nickname, &c.name) {
        (Some(_), Some(n)) if !n.is_empty() => format!("{} · {}", n, c.device_label.as_deref().unwrap_or("")),
        _ => c.device_label.clone().unwrap_or_default(),
    };
    let state_line = match c.state {
        ContactState::Accepted => {
            text::linked_by_sentence(c.linked_via == Some(LinkedVia::Invite), &date(&c.created_at))
        }
        ContactState::PendingIn => text::STATE_PENDING_IN.into(),
        ContactState::PendingOut => text::STATE_PENDING_OUT.into(),
        ContactState::Declined => text::STATE_DECLINED.into(),
        ContactState::Blocked => text::STATE_BLOCKED.into(),
    };
    let action = |a: &str| format!("/contacts/{}/{a}", c.device_id);
    let renamed = view.renamed.as_ref().map(|(m, ok)| feedback(m, *ok)).unwrap_or_default();
    let ask = match view.ask {
        Some(Ask::Block) => block_question(token, &action("block"), &name, "contact", &url),
        Some(Ask::Remove) => format!(
            r#"<div class="ask" role="alert"><p>{q}</p><div class="actions">{yes} <a class="button secondary" href="{url}">{cancel}</a></div></div>"#,
            q = esc(&text::ask_remove(&name)),
            yes = button_form(&action("remove"), token, text::REMOVE, "danger", &[("step", "do")]),
            url = esc(&url),
            cancel = esc(text::CANCEL),
        ),
        None => String::new(),
    };
    let agent_sections = if c.state == ContactState::Accepted {
        what_they_see(shared, &c, view.saved.as_deref())?
            + &what_they_show(token, &c, view.remote.as_ref())
            + &format!(
                r#"<details class="card fold" id="folders-detail"{open}><summary>{title}</summary>{given}{received}</details>"#,
                open =
                    if view.shares.is_some() || view.ask_end.is_some() || view.pulled.is_some() { " open" } else { "" },
                title = esc(text::FOLDERS_DETAIL),
                given = share::given_section(shared, &c, view.shares.as_ref(), view.ask_end.as_deref())?,
                received = share::received_section(shared, &c, view.pulled)?,
            )
    } else {
        waiting_ui::verify_section(shared, &c, &view.pin.clone().unwrap_or_default())?
    };
    let block_button = if c.state == ContactState::Blocked {
        String::new()
    } else {
        button_form(&action("block"), token, text::BLOCK, "secondary", &[("step", "ask"), ("page", "contact")])
    };

    Ok(Page {
        nav: Nav::Contacts,
        kind: "contact",
        url,
        live: Some(rev),
        side: true,
        body: format!(
            r#"{back}<section class="card">
<div class="person">{avatar}<div><h1>{name}</h1>
<p class="muted">{subtitle}</p></div></div>
<p class="idline">{idline}</p>
<p>{state_line}</p>
{rename_form}
{renamed}
</section>
{agent_sections}
<section class="plain">
<div class="actions">{block_button}{remove}</div>
{ask}
</section>"#,
            back = if c.state == ContactState::Accepted {
                format!(
                    r#"<p class="back"><a href="/contacts/{}/sheet">{}</a></p>"#,
                    esc(&c.device_id),
                    esc(&text::back_to_sheet(&name))
                )
            } else {
                String::new()
            },
            avatar = avatar_of(&c, if c.state == ContactState::PendingIn { "large knocking" } else { "large" }),
            name = esc(&name),
            subtitle = esc(&subtitle),
            idline = id_line(&c.device_id),
            state_line = esc(&state_line),
            rename_form = form(
                &action("rename"),
                token,
                &format!(
                    r#"<label for="nickname">{label}</label><div class="inline"><input id="nickname" name="nickname" value="{value}" maxlength="64" placeholder="{placeholder}"> <button>{save}</button></div>"#,
                    label = esc(text::NICKNAME),
                    value = esc(c.nickname.as_deref().unwrap_or("")),
                    placeholder = esc(c.name.as_deref().unwrap_or("")),
                    save = esc(text::SAVE),
                )
            ),
            // The sheet of a linked contact ends the link.
            remove = if c.state == ContactState::Accepted && view.ask != Some(Ask::Remove) {
                String::new()
            } else {
                button_form(&action("remove"), token, text::REMOVE, "secondary", &[("step", "ask")])
            },
        ),
    })
}

/// Every own agent with a switch for this contact.
fn what_they_see(shared: &Shared, c: &Contact, saved: Option<&str>) -> anyhow::Result<String> {
    let token = shared.token();
    let name = c.display_name();
    let all = shared.store.agents()?;
    let rows = if all.is_empty() {
        format!(r#"<p class="hint">{}</p>"#, esc(text::NO_OWN_AGENTS))
    } else {
        let mut rows = String::from(r#"<ul class="switches">"#);
        for a in &all {
            let everyone = a.visible_to_all();
            let label = if everyone { format!("{} ({})", a.name, text::ALL_CONTACTS) } else { a.name.clone() };
            rows.push_str(&format!(
                "<li>{}</li>",
                switch(
                    &format!("/agents/{}/visibility", a.name),
                    token,
                    &[("contact", &c.device_id), ("back", "contact")],
                    &label,
                    a.visible_to_contact(&c.device_id),
                    everyone,
                    saved == Some(a.name.as_str()),
                )
            ));
        }
        rows.push_str("</ul>");
        rows
    };
    Ok(format!(
        r#"<section class="card" id="what-they-see"><h2>{}</h2>{rows}</section>"#,
        esc(&text::what_they_see(&name))
    ))
}

/// The contact's agents that we may see. Rendered here after Refresh; otherwise the script
/// fills it from `GET /api/contacts/{id}/agents`, so the page never waits for the network.
fn what_they_show(token: &str, c: &Contact, remote: Option<&Result<Vec<AgentInfo>, String>>) -> String {
    let name = c.display_name();
    let (loaded, list) = match remote {
        Some(Ok(agents)) => (true, remote_agents_html(agents, &name)),
        Some(Err(msg)) => (true, format!(r#"<p class="feedback bad" role="status">{}</p>"#, esc(msg))),
        None => (false, String::new()),
    };
    format!(
        r#"<section class="card" id="what-they-show" data-contact="{id}" data-empty="{empty}" data-loading="{loading}" data-error="{error}"{loaded}>
<h2>{title}</h2>
<div id="remote-agents" aria-live="polite">{list}</div>
{refresh}
</section>"#,
        id = esc(&c.device_id),
        empty = esc(&text::shows_nothing(&name)),
        loading = esc(text::LOADING),
        error = esc(&text::not_reachable(&name)),
        loaded = if loaded { " data-loaded" } else { "" },
        title = esc(&text::what_they_show(&name)),
        refresh =
            button_form(&format!("/contacts/{}/refresh", c.device_id), token, text::REFRESH, "secondary small", &[]),
    )
}

fn remote_agents_html(agents: &[AgentInfo], name: &str) -> String {
    if agents.is_empty() {
        return format!(r#"<p class="hint">{}</p>"#, esc(&text::shows_nothing(name)));
    }
    let rows: String = agents
        .iter()
        .map(|a| {
            format!(
                r#"<li class="row"><div class="grow"><strong>{}</strong><br><span class="muted">{}</span></div></li>"#,
                esc(&a.name),
                esc(&a.description)
            )
        })
        .collect();
    format!(r#"<ul class="rows">{rows}</ul>"#)
}

async fn contact_action(
    State(shared): State<Arc<Shared>>,
    Path((id, action)): Path<(String, String)>,
    Form(f): Fields,
) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let page = match handle_contact_action(&shared, &id, &action, &f).await {
        Ok(page) => page,
        Err(e) => Err(e),
    };
    render(&shared, page)
}

async fn handle_contact_action(
    shared: &Arc<Shared>,
    id: &str,
    action: &str,
    f: &HashMap<String, String>,
) -> anyhow::Result<anyhow::Result<Page>> {
    let store = &shared.store;
    let step_do = f.get("step").map(String::as_str) == Some("do");
    let from_contact_page = f.get("page").map(String::as_str) == Some("contact");
    let Some(c) = store.contact(id)? else {
        return Ok(contacts_page(shared, ContactsView::default()));
    };
    let name = c.display_name();
    let notice = |s: Section, m: String, ok: bool| ContactsView { notice: Some((s, m, ok)), ..Default::default() };
    // What the sheet of a contact holds is answered on the sheet, also for a form that does
    // not say where it stands.
    const SHEET_ONLY: [&str; 10] =
        ["types", "get-files", "hold", "hold-incoming", "tasks", "diagnose", "max-days", "pin", "verify", "lock"];
    let from = f.get("page").map(String::as_str);
    if (from == Some("sheet") || from.is_none() && SHEET_ONLY.contains(&action))
        && c.state == ContactState::Accepted
        && let Some(page) = super::sheet::action(shared, &c, action, f).await?
    {
        return Ok(page);
    }
    if let Some(page) = waiting_ui::contact_pin_action(shared, &c, action, f).await? {
        return Ok(page);
    }

    Ok(match action {
        "open" => {
            let Some(device) = parse_device_id(&c.device_id) else {
                return Ok(contacts_page(shared, ContactsView::default()));
            };
            let view = match linking::open(shared, device).await {
                Ok(r) if r.outcome == LinkOutcome::Linked => {
                    let name = r.contact.as_ref().map(Contact::display_name).unwrap_or(name);
                    notice(Section::Linked, text::linked_with(&name), true)
                }
                Ok(_) => notice(Section::Waiting, text::KNOCKED.into(), true),
                Err(e) => notice(Section::Knocking, e.to_string(), false),
            };
            contacts_page(shared, view)
        }
        "decline" if c.state == ContactState::PendingIn => {
            linking::refuse_contact(shared, id, ContactState::Declined)?;
            contacts_page(shared, notice(Section::Knocking, text::declined_knock(&name), true))
        }
        "cancel" if c.state == ContactState::PendingOut => {
            linking::remove_contact(shared, id)?;
            contacts_page(shared, notice(Section::Waiting, text::cancelled_knock(&name), true))
        }
        "block" if !step_do => {
            if from_contact_page {
                contact_page(shared, id, ContactView { ask: Some(Ask::Block), ..Default::default() })
            } else {
                contacts_page(shared, ContactsView { ask_block: Some(id.to_owned()), ..Default::default() })
            }
        }
        "block" => {
            linking::refuse_contact(shared, id, ContactState::Blocked)?;
            let section = if c.state == ContactState::Accepted { Section::Linked } else { Section::Knocking };
            contacts_page(shared, notice(section, text::blocked(&name), true))
        }
        "remove" if !step_do => contact_page(shared, id, ContactView { ask: Some(Ask::Remove), ..Default::default() }),
        "remove" => {
            linking::remove_contact(shared, id)?;
            contacts_page(shared, notice(Section::Linked, text::removed(&name), true))
        }
        "refresh" if c.state == ContactState::Accepted => {
            let remote = api::fetch_contact_agents(shared, &c).await.map_err(|(_, msg)| msg);
            contact_page(shared, id, ContactView { remote: Some(remote), ..Default::default() })
        }
        "end-share" if !step_do => {
            let ask_end = f.get("grant").cloned();
            contact_page(shared, id, ContactView { ask_end, ..Default::default() })
        }
        "end-share" => {
            let grant = f.get("grant").map(String::as_str).unwrap_or_default();
            let answer = match shared.store.given_grant(grant)?.filter(|g| g.contact == c.device_id) {
                Some(g) => match grants::end(shared, &g.id)? {
                    Ok(g) => (text::share_ended(&g.label), true),
                    Err(e) => (e.to_string(), false),
                },
                None => (grants::GrantError::NoSuchGrant.to_string(), false),
            };
            contact_page(shared, id, ContactView { shares: Some(answer), ..Default::default() })
        }
        "refresh-shares" if c.state == ContactState::Accepted => {
            let pulled = match parse_device_id(&c.device_id) {
                Some(device) => grants::pull(shared, device).await?,
                None => grants::Pulled::NotAContact,
            };
            contact_page(shared, id, ContactView { pulled: Some(pulled), ..Default::default() })
        }
        "rename" => {
            let result = api::set_nickname(shared, id, f.get("nickname").map(String::as_str))?;
            let renamed = match result {
                Ok(()) => (text::SAVED.to_owned(), true),
                Err(msg) => (msg.to_owned(), false),
            };
            contact_page(shared, id, ContactView { renamed: Some(renamed), ..Default::default() })
        }
        _ => contacts_page(shared, ContactsView::default()),
    })
}

// ---------- agents ----------

#[derive(Default)]
pub(super) struct AgentsView {
    /// The answer to Add agent, and what was typed if it failed.
    pub added: Option<(String, bool)>,
    /// The agent that was just added: what it should do is the next question.
    pub new_agent: Option<String>,
    pub typed: Option<(String, String)>,
    /// What was typed under "When a message arrives" in Add agent, if it failed.
    pub typed_on_message: Option<run_ui::OnMessageForm>,
    /// The answer to "When a message arrives" of one agent, and what was typed if it failed.
    pub on_message: Option<(String, (String, bool), Option<run_ui::OnMessageForm>)>,
    /// The switch that was just saved: agent and contact (or `*`).
    pub saved: Option<(String, String)>,
    pub ask_delete: Option<String>,
    pub deleted: Option<String>,
    /// The answer to the limit's form, and what was typed if it failed.
    pub limit: Option<((String, bool), Option<String>)>,
}

async fn agents(State(shared): State<Arc<Shared>>) -> Response {
    render(&shared, agents_page(&shared, AgentsView::default()))
}

/// "Visible to Ben and Anna", counting only linked contacts.
pub(super) fn visibility_sentence(agent: &Agent, linked: &[Contact]) -> String {
    let names: Vec<String> =
        linked.iter().filter(|c| agent.visible_to.contains(&c.device_id)).map(|c| c.told_apart(linked)).collect();
    text::visible_to(agent.visible_to_all(), &names)
}

pub(super) fn linked_contacts(shared: &Shared) -> anyhow::Result<Vec<Contact>> {
    Ok(shared.store.contacts()?.into_iter().filter(|c| c.state == ContactState::Accepted).collect())
}

pub(super) fn agents_page(shared: &Shared, view: AgentsView) -> anyhow::Result<Page> {
    let rev = shared.rev();
    let token = shared.token();
    let linked = linked_contacts(shared)?;
    let all = shared.store.agents()?;
    let connect = ConnectCommands::new(shared);
    let shares = shared.store.active_given_per_agent()?;
    let mut body = format!(r#"<h1 class="visually-hidden">{}</h1>"#, esc(text::AGENTS_TITLE));
    if let Some(name) = &view.deleted {
        body.push_str(&format!(r#"<section class="card">{}</section>"#, feedback(&text::agent_deleted(name), true)));
    }
    if all.is_empty() {
        body.push_str(&format!(r#"<p class="empty">{}</p>"#, esc(text::NO_AGENTS)));
    }
    for a in &all {
        let action = format!("/agents/{}/visibility", a.name);
        let saved = |contact: &str| view.saved.as_ref().is_some_and(|(n, c)| *n == a.name && c == contact);
        let everyone = a.visible_to_all();
        let is_app = shared.store.is_app(&a.name)?;
        let mut switches = if is_app {
            String::new()
        } else {
            switch(&action, token, &[("contact", ALL)], text::ALL_CONTACTS, everyone, false, saved(ALL))
        };
        if is_app {
            // Whom an app knows, its key and the rest are in its card under Apps.
            switches.push_str(&format!(
                r#"<p><a class="pill small" href="/apps#app-{}">{}</a></p>"#,
                esc(&a.name),
                esc(text::APPS_OPEN_CARD)
            ));
        } else if linked.is_empty() {
            switches.push_str(&format!(r#"<p class="hint">{}</p>"#, esc(text::NO_CONTACTS_TO_SHOW)));
        } else {
            switches.push_str(r#"<ul class="switches">"#);
            for c in &linked {
                let on = a.visible_to_contact(&c.device_id);
                let label = c.told_apart(&linked);
                let row =
                    switch(&action, token, &[("contact", &c.device_id)], &label, on, everyone, saved(&c.device_id));
                switches.push_str(&format!("<li>{row}</li>"));
            }
            switches.push_str("</ul>");
        }
        let ask = if view.ask_delete.as_deref() == Some(&a.name) {
            format!(
                r#"<div class="ask" role="alert"><p>{q}</p><div class="actions">{yes} <a class="button secondary" href="/agents">{cancel}</a></div></div>"#,
                q = esc(&text::ask_delete_agent(&a.name)),
                yes = button_form(
                    &format!("/agents/{}/delete", a.name),
                    token,
                    text::DELETE,
                    "danger",
                    &[("step", "do")]
                ),
                cancel = esc(text::CANCEL),
            )
        } else {
            String::new()
        };
        let description = if a.description.is_empty() {
            String::new()
        } else {
            format!(r#"<p class="muted">{}</p>"#, esc(&a.description))
        };
        let shares = match shares.iter().find(|(n, _)| *n == a.name) {
            Some((_, n)) if *n > 0 => format!(r#"<p class="shares">{}</p>"#, esc(&text::shares_n(*n as usize))),
            _ => String::new(),
        };
        let mine = view.on_message.as_ref().filter(|(n, _, _)| *n == a.name);
        let on_message = run_ui::section(
            shared,
            a,
            &linked,
            mine.map(|(_, answer, _)| answer),
            mine.and_then(|(_, _, t)| t.as_ref()),
        )?;
        // This agent is in the making in "Ask Klopf": the way back there.
        let chat = if shared.chat.agent_on().is_some_and(|name| name == a.name) {
            format!(
                r##"<p class="back back--chat"><a href="/#last">{}</a> <span class="quiet">{}</span></p>"##,
                esc(text::BACK_TO_ASK_KLOPF),
                esc(text::CHAT_AGENT_MAKING_HERE)
            )
        } else {
            String::new()
        };
        // Folded, one line says what it is and who sees it. It stands open when it is the only
        // one, when something was just done to it, and while its command needs the person.
        let touched = view.saved.as_ref().is_some_and(|(n, _)| *n == a.name)
            || view.ask_delete.as_deref() == Some(&a.name)
            || view.on_message.as_ref().is_some_and(|(n, ..)| *n == a.name)
            || view.new_agent.as_deref() == Some(&a.name);
        let open = all.len() == 1 || touched || a.on_message.paused || !chat.is_empty();
        body.push_str(&format!(
            r#"<details class="card agent fold" id="agent-{name}"{open}>
<summary><h2>{name}</h2><span class="visibility">{sentence}</span></summary>
{chat}
{description}
{shares}
{switches}
{on_message}
{connect}
<div class="actions">{delete}</div>
{ask}
</details>"#,
            open = if open { " open" } else { "" },
            name = esc(&a.name),
            sentence = esc(&visibility_sentence(a, &linked)),
            connect = if is_app {
                String::new()
            } else {
                format!(
                    r#"<details class="connect"><summary>{}</summary>{}</details>"#,
                    esc(text::CONNECT_TITLE),
                    connect.render(&a.name)
                )
            },
            delete = button_form(
                &format!("/agents/{}/delete", a.name),
                token,
                text::DELETE,
                "secondary",
                &[("step", "ask")]
            ),
        ));
    }

    let (typed_name, typed_description) = view.typed.clone().unwrap_or_default();
    let mut added = view.added.as_ref().map(|(m, ok)| feedback(m, *ok)).unwrap_or_default();
    if let Some(name) = &view.new_agent {
        added.push_str(&format!(
            r#"<p><a class="pill small" href="/agents/{}/script">{}</a></p>"#,
            esc(name),
            esc(text::SCRIPT_LET_AI)
        ));
    }
    body.push_str(&format!(
        r#"<details class="card fold" id="add-agent"{open}><summary><h2>{title}</h2></summary>
{form}
{added}
<p class="hint">{before}<code>{code}</code>{after}</p>
</details>"#,
        open = if all.is_empty() || view.added.is_some() { " open" } else { "" },
        title = esc(text::ADD_AGENT_TITLE),
        form = form(
            "/agents/add",
            token,
            &format!(
                r#"<label for="agent-name">{name_label}</label>
<input id="agent-name" name="name" value="{name}" required maxlength="32" pattern="[a-z0-9][a-z0-9\-]{{0,31}}" placeholder="books" autocomplete="off" autocapitalize="none" spellcheck="false" aria-describedby="agent-name-rule">
<p class="hint rule" id="agent-name-rule">{rule}</p>
<label for="agent-description">{description_label}</label>
<input id="agent-description" name="description" value="{description}" maxlength="200">
<div class="on-message">{on_message}</div>
<p><button>{button}</button></p>"#,
                name_label = esc(text::AGENT_NAME),
                name = esc(&typed_name),
                rule = esc(text::AGENT_NAME_RULE),
                description_label = esc(text::AGENT_DESCRIPTION),
                description = esc(&typed_description),
                on_message = run_ui::fields(
                    "new",
                    &view.typed_on_message.clone().unwrap_or_else(|| run_ui::OnMessageForm {
                        minutes: crate::store::DEFAULT_RUN_MINUTES.to_string(),
                        tell_progress: true,
                        ..Default::default()
                    }),
                    &linked,
                    "",
                    text::COMMAND_HINT,
                ),
                button = esc(text::ADD_AGENT_BUTTON),
            )
        ),
        before = esc(text::AGENTS_HINT_BEFORE),
        code = esc(text::AGENTS_HINT_CODE),
        after = esc(text::AGENTS_HINT_AFTER),
    ));
    body.push_str(&limit_card(shared, token, view.limit.as_ref())?);
    Ok(Page { nav: Nav::Agents, kind: "agents", url: "/agents".into(), live: Some(rev), side: true, body })
}

/// The commands that connect an agent to this daemon, as `klopf agent connect` prints them.
struct ConnectCommands(crate::connect::Connect);

impl ConnectCommands {
    fn new(shared: &Shared) -> Self {
        ConnectCommands(crate::connect::Connect::new(&shared.data_dir, shared.http_port()))
    }

    fn render(&self, agent: &str) -> String {
        let c = &self.0;
        let send = c.shell(&["send", "--from", agent, "<contact>/<agent>", "<text>"]);
        let inbox = c.shell(&["inbox", "--agent", agent]);
        format!(
            "{}{}{}{}{}",
            copy_block(text::CLAUDE_CODE_LABEL, &c.claude_code(agent)),
            copy_block(text::CODEX_LABEL, &c.codex(agent)),
            copy_block(text::MCP_CONFIG_LABEL, &c.json(agent)),
            copy_block(text::CLI_SEND_LABEL, &send),
            copy_block(text::CLI_INBOX_LABEL, &inbox)
        )
    }
}

async fn add_agent(State(shared): State<Arc<Shared>>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or("");
    let typed = run_ui::OnMessageForm::from_fields(&f);
    let added = match typed.update(true) {
        Err(e) => Ok(Err(e)),
        Ok(update) if update.level == crate::store::Level::Nothing => {
            agents::add(&shared, get("name"), get("description")).map(|r| r.map_err(|e| e.to_string()))
        }
        Ok(update) => {
            agents::add_with(&shared, get("name"), get("description"), Some(&update), crate::store::ChangedBy::Page)
                .map(|r| r.map_err(|e| e.to_string()))
        }
    };
    let view = match added {
        Ok(Ok(a)) => AgentsView {
            added: Some((text::agent_added(&a.name), true)),
            new_agent: (a.on_message.level != crate::store::Level::Command).then(|| a.name.clone()),
            ..Default::default()
        },
        Ok(Err(e)) => AgentsView {
            added: Some((e, false)),
            typed: Some((get("name").to_owned(), get("description").to_owned())),
            typed_on_message: Some(typed),
            ..Default::default()
        },
        Err(e) => return render(&shared, Err(e)),
    };
    render(&shared, agents_page(&shared, view))
}

/// One switch: an agent shown to or hidden from one contact, or all contacts.
/// `back=contact` answers with that contact's page instead of the Agents page.
async fn agent_visibility(State(shared): State<Arc<Shared>>, Path(name): Path<String>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let contact = f.get("contact").cloned().unwrap_or_default();
    let visible = f.contains_key("visible");
    let back_to_contact = f.get("back").map(String::as_str) == Some("contact");
    let page = save_switch(&shared, &name, &contact, visible).and_then(|known| {
        let saved = known.then(|| (name.clone(), contact.clone()));
        if back_to_contact {
            let saved = saved.map(|(agent, _)| agent);
            contact_page(&shared, &contact, ContactView { saved, ..Default::default() })
        } else {
            agents_page(&shared, AgentsView { saved, ..Default::default() })
        }
    });
    render(&shared, page)
}

/// Returns false, and changes nothing, for an unknown agent or a contact that is not linked.
pub(super) fn save_switch(shared: &Shared, agent: &str, contact: &str, visible: bool) -> anyhow::Result<bool> {
    if shared.store.agent(agent)?.is_none() || shared.store.is_klopf_agent(agent)? {
        return Ok(false);
    }
    if contact == ALL {
        // An app knows the ticked contacts only.
        if shared.store.is_app(agent)? {
            return Ok(false);
        }
        // All contacts on replaces the single choices; off hides the agent from everyone.
        let list = if visible { vec![ALL.to_owned()] } else { vec![] };
        agents::set_visibility(shared, agent, &list)?;
        return Ok(true);
    }
    match shared.store.contact(contact)? {
        Some(c) if c.state == ContactState::Accepted => {
            agents::set_visible(shared, agent, contact, visible)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

async fn delete_agent(State(shared): State<Arc<Shared>>, Path(name): Path<String>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let view = if f.get("step").map(String::as_str) == Some("do") {
        match agents::delete(&shared, &name) {
            Ok(true) => AgentsView { deleted: Some(name), ..Default::default() },
            Ok(false) => AgentsView::default(),
            Err(e) => return render(&shared, Err(e)),
        }
    } else {
        AgentsView { ask_delete: Some(name), ..Default::default() }
    };
    render(&shared, agents_page(&shared, view))
}

// ---------- activity ----------

const ACTIVITY_PAGE_SIZE: u32 = 50;

#[derive(Debug, Default, serde::Deserialize)]
struct ActivityQuery {
    agent: Option<String>,
    contact: Option<String>,
    /// `messages`, `files` or `all`.
    show: Option<String>,
    page: Option<u32>,
}

impl ActivityQuery {
    fn filter(&self) -> ActivityFilter {
        let some = |v: &Option<String>| v.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned);
        let agent = some(&self.agent);
        // The steps of tasks are told in the conversation and in Records: here only when asked.
        let klopf = match Show::parse(self.show.as_deref()) {
            Show::Tasks => Some(true),
            _ if agent.is_none() => Some(false),
            _ => None,
        };
        ActivityFilter { agent, contact: some(&self.contact), klopf }
    }

    fn page(&self) -> u32 {
        self.page.unwrap_or(1).clamp(1, 100_000)
    }
}

/// `/activity?show=..&agent=..&contact=..&page=..`, leaving out what is empty.
fn activity_url(filter: &ActivityFilter, show: Show, page: u32) -> String {
    let mut parts = vec![];
    if show != Show::All {
        parts.push(format!("show={}", show.as_str()));
    }
    if let Some(a) = &filter.agent {
        parts.push(format!("agent={}", url_encode(a)));
    }
    if let Some(c) = &filter.contact {
        parts.push(format!("contact={}", url_encode(c)));
    }
    if page > 1 {
        parts.push(format!("page={page}"));
    }
    if parts.is_empty() { "/activity".into() } else { format!("/activity?{}", parts.join("&")) }
}

pub(super) fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Names, labels and sentences for messages, from one read of the contacts.
struct MessageWords {
    contacts: Vec<Contact>,
}

impl MessageWords {
    fn new(shared: &Shared) -> anyhow::Result<Self> {
        Ok(MessageWords { contacts: shared.store.contacts()? })
    }

    fn name(&self, device_id: &str) -> String {
        self.contacts
            .iter()
            .find(|c| c.device_id == device_id)
            .map(Contact::display_name)
            .unwrap_or_else(|| super::html::short(device_id).to_owned())
    }

    /// `ben/books`: the other side's agent.
    fn remote(&self, m: &Message) -> String {
        let agent = if m.direction.is_in() { &m.from_agent } else { &m.to_agent };
        files_ui::address_in_words(&self.contacts, &m.contact, agent)
    }

    fn sentence(&self, m: &Message) -> String {
        if m.direction.is_in() && matches!(m.state.as_str(), "held_in" | "discarded") {
            // It never reached the agent: as Home shows a held message.
            text::sent_sentence(&self.remote(m), &m.to_agent)
        } else if m.direction.is_in() {
            text::received_sentence(&m.to_agent, &self.remote(m))
        } else if m.state == "held" {
            text::held_message(&m.from_agent, &self.remote(m))
        } else {
            text::sent_sentence(&m.from_agent, &self.remote(m))
        }
    }

    /// The state label, its CSS class, and the reason below it for a rejected message.
    fn label(&self, shared: &Shared, m: &Message) -> anyhow::Result<(String, &'static str, Option<String>)> {
        if m.direction.is_in() {
            match m.state.as_str() {
                "held_in" => return Ok((text::WAITING_FOR_YOUR_OK.into(), "waiting", None)),
                "discarded" => return Ok((text::DISCARDED.into(), "bad", None)),
                _ => {}
            }
            let cursor = shared.store.inbox_cursor(&m.to_agent)?;
            return Ok(if m.inbox_pos.is_some_and(|pos| pos > cursor) {
                if shared.store.agent(&m.to_agent)?.is_none() {
                    (text::deleted_before_reading(&m.to_agent), "done", None)
                } else if shared.store.is_app(&m.to_agent)? {
                    (text::not_marked_by_app(&m.to_agent), "waiting", Some(text::APP_LOOKS_WHEN_ASKED.into()))
                } else {
                    (text::waiting_for_agent(&m.to_agent), "waiting", None)
                }
            } else {
                (text::READ.into(), "done", None)
            });
        }
        Ok(match m.state.as_str() {
            "held" => (text::WAITING_FOR_YOUR_OK.into(), "waiting", None),
            "queued" => (text::waiting_offline(&self.name(&m.contact)), "waiting", None),
            "done" => match m.progress() {
                Some(p) => {
                    let class = if p == Progressed::Stopped { "bad" } else { "waiting" };
                    (text::progressed(&m.to_agent, p), class, None)
                }
                None => (text::DELIVERED.into(), "done", None),
            },
            "expired" => (text::GAVE_UP_AT_DEADLINE.into(), "bad", None),
            _ => {
                let code = m.error.clone().unwrap_or_default();
                (text::NOT_DELIVERED.into(), "bad", Some(text::message_reason(&code, &self.name(&m.contact))))
            }
        })
    }
}

pub(super) fn when(timestamp: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(timestamp)
        .map(|t| t.with_timezone(&chrono::Local).format("%-d %B %Y, %H:%M:%S").to_string())
        .unwrap_or_default()
}

async fn activity(State(shared): State<Arc<Shared>>, Query(q): Query<ActivityQuery>) -> Response {
    render(&shared, activity_page(&shared, &q, None))
}

/// Counts the messages of an agent up to `upto` as read. False where nothing changed: they
/// were read meanwhile, or the agent is gone.
pub(super) fn mark_up_to(shared: &Shared, agent: &str, upto: i64) -> anyhow::Result<bool> {
    let unread = shared.store.unread_by_agent()?.into_iter().find(|u| u.agent == agent);
    let done = match unread {
        Some(u) if upto > 0 => shared.store.advance_inbox_cursor(agent, upto.min(u.upto))?,
        _ => false,
    };
    if done {
        shared.bump();
    }
    Ok(done)
}

/// "Mark as read": what an agent had not fetched when the page was made counts as read. What
/// arrived since stays new.
async fn mark_read(State(shared): State<Arc<Shared>>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let page = (|| -> anyhow::Result<Page> {
        let agent = f.get("agent").map(String::as_str).unwrap_or_default();
        let upto = f.get("upto").and_then(|v| v.parse::<i64>().ok()).unwrap_or_default();
        let done = mark_up_to(&shared, agent, upto)?;
        activity_page(&shared, &ActivityQuery::default(), done.then(|| text::marked_as_read(agent)))
    })();
    render(&shared, page)
}

/// One row of Activity: a conversation, a file row, a run, a changed or paused command, or
/// a run of the person's AI program that wrote things to do.
enum ActivityItem {
    Messages(Box<crate::store::ActivityRow>),
    File(Box<FileItem>),
    Run(Box<crate::store::Run>),
    Command(Box<crate::store::CommandEvent>),
    Write(Box<crate::store::WriteRun>),
}

impl ActivityItem {
    fn at(&self) -> &str {
        match self {
            ActivityItem::Messages(r) => &r.latest.created_at,
            ActivityItem::File(f) => f.at(),
            ActivityItem::Run(r) => &r.started_at,
            ActivityItem::Command(e) => &e.at,
            ActivityItem::Write(w) => &w.started_at,
        }
    }
}

/// The rows of one page, newest first, and whether there are more. Conversations and file rows
/// are merged by time, so the first `page` pages of each are read.
fn activity_items(
    shared: &Shared,
    filter: &ActivityFilter,
    show: Show,
    page: u32,
) -> anyhow::Result<(Vec<ActivityItem>, bool)> {
    let upto = page * ACTIVITY_PAGE_SIZE;
    let mut items = vec![];
    if show.messages() {
        let (list, _) = shared.store.activity(filter, 0, upto + 1)?;
        items.extend(list.into_iter().map(|r| ActivityItem::Messages(Box::new(r))));
    }
    if show.files() {
        let files = files_ui::file_items(shared, filter.agent.as_deref(), filter.contact.as_deref(), upto + 1)?;
        items.extend(files.into_iter().map(|f| ActivityItem::File(Box::new(f))));
    }
    // Runs and commands show with everything: they are neither messages nor files.
    if show == Show::All {
        let fits = |agent: &str| filter.agent.as_deref().is_none_or(|a| a == agent);
        let runs = shared.store.all_runs(upto + 1)?;
        items.extend(
            runs.into_iter()
                .filter(|r| fits(&r.agent) && filter.contact.as_deref().is_none_or(|c| c == r.started_by))
                .map(|r| ActivityItem::Run(Box::new(r))),
        );
        if filter.contact.is_none() {
            let events = shared.store.command_events(filter.agent.as_deref(), upto + 1)?;
            items.extend(events.into_iter().map(|e| ActivityItem::Command(Box::new(e))));
        }
        // A program that wrote things for a contact's computer belongs to no agent.
        {
            let writes = shared.store.all_writes(upto + 1)?;
            items.extend(
                writes
                    .into_iter()
                    .filter(|w| {
                        let contact = crate::daemon::checks::of_key(&w.contact).map_or(w.contact.as_str(), |(_, c)| c);
                        filter.contact.as_deref().is_none_or(|c| c == contact)
                    })
                    .filter(|w| {
                        filter.agent.is_none()
                            || filter.agent.as_deref() == crate::daemon::scripts::agent_of(&w.contact)
                    })
                    .map(|w| ActivityItem::Write(Box::new(w))),
            );
        }
    }
    items.sort_by(|a, b| b.at().cmp(a.at()));
    let more = items.len() > upto as usize;
    let items: Vec<ActivityItem> =
        items.into_iter().skip(((page - 1) * ACTIVITY_PAGE_SIZE) as usize).take(ACTIVITY_PAGE_SIZE as usize).collect();
    Ok((items, more))
}

fn activity_page(shared: &Shared, q: &ActivityQuery, note: Option<String>) -> anyhow::Result<Page> {
    let rev = shared.rev();
    let filter = q.filter();
    let show = Show::parse(q.show.as_deref());
    let page = q.page();
    let (list, more) = activity_items(shared, &filter, show, page)?;
    let words = MessageWords::new(shared)?;
    let file_words = FileWords { contacts: words.contacts.clone() };

    let mut rows = String::new();
    for item in &list {
        let row = match item {
            ActivityItem::Messages(row) => row,
            ActivityItem::File(f) => {
                rows.push_str(&file_words.row(shared, f, &ago(f.at()))?);
                continue;
            }
            ActivityItem::Run(r) => {
                rows.push_str(&run_ui::run_row(r, &words.contacts));
                continue;
            }
            ActivityItem::Command(e) => {
                rows.push_str(&run_ui::command_row(e));
                continue;
            }
            ActivityItem::Write(w) => {
                rows.push_str(&run_ui::write_row(w, &words.contacts));
                continue;
            }
        };
        let m = &row.latest;
        let (label, class, reason) = words.label(shared, m)?;
        // Why a message to an app waits stands once above the list.
        let reason = reason.filter(|_| !m.direction.is_in());
        let reason = reason.map(|r| format!(r#"<p class="reason">{}</p>"#, esc(&r))).unwrap_or_default();
        let (title, sentence) = if row.count > 1 {
            let own = if m.direction.is_in() { &m.to_agent } else { &m.from_agent };
            (
                format!(
                    r#"<span class="line"><strong>{}</strong> <span class="count">{}</span></span>"#,
                    esc(&text::conversation_title(own, &words.remote(m))),
                    esc(&text::messages_count(row.count))
                ),
                format!(r#"<span class="line muted">{}</span>"#, esc(&words.sentence(m))),
            )
        } else {
            (String::new(), format!(r#"<span class="line"><strong>{}</strong></span>"#, esc(&words.sentence(m))))
        };
        rows.push_str(&format!(
            r#"<li class="row"><a class="rowlink" href="/activity/{seq}">{dir}<span class="rowtext">{title}{sentence}<span class="snippet">{snippet}</span><span class="line muted small">{ago}</span></span></a>{failed}<span class="state {class}">{label}</span>{reason}</li>"#,
            dir = direction(m.direction.is_in()),
            seq = m.seq,
            failed = super::conversation::failed_mark(m.failed),
            snippet = esc(&snippet(&m.text)),
            ago = esc(&ago(&m.created_at)),
            label = esc(&label),
        ));
    }

    // Filters: own agents, and contacts that are linked or appear in the list.
    let option = |value: &str, label: &str, selected: bool| {
        format!(r#"<option value="{}"{}>{}</option>"#, esc(value), if selected { " selected" } else { "" }, esc(label))
    };
    let mut agent_options = option("", text::FILTER_ANY_AGENT, filter.agent.is_none());
    for a in shared.store.agents()? {
        agent_options.push_str(&option(&a.name, &a.name, filter.agent.as_deref() == Some(&a.name)));
    }
    let mut contact_options = option("", text::FILTER_ANY_CONTACT, filter.contact.is_none());
    for c in words
        .contacts
        .iter()
        .filter(|c| c.state == ContactState::Accepted || filter.contact.as_deref() == Some(&c.device_id))
    {
        contact_options.push_str(&option(
            &c.device_id,
            &c.told_apart(&words.contacts),
            filter.contact.as_deref() == Some(&c.device_id),
        ));
    }
    let mut show_options = String::new();
    for s in [Show::All, Show::Messages, Show::Files, Show::Tasks] {
        show_options.push_str(&option(s.as_str(), s.label(), s == show));
    }
    let filters = format!(
        r#"<form method="get" action="/activity" class="filters">
<div><label for="f-show">{show_label}</label><select id="f-show" name="show" data-autosubmit>{show_options}</select></div>
<div><label for="f-agent">{agent_label}</label><select id="f-agent" name="agent" data-autosubmit>{agent_options}</select></div>
<div><label for="f-contact">{contact_label}</label><select id="f-contact" name="contact" data-autosubmit>{contact_options}</select></div>
<button class="small nojs">{filter}</button>
</form>"#,
        show_label = esc(text::FILTER_SHOW),
        agent_label = esc(text::FILTER_AGENT),
        contact_label = esc(text::FILTER_CONTACT),
        filter = esc(text::FILTER),
    );

    let filtered = filter.agent.is_some() || filter.contact.is_some() || show != Show::All;
    let content = if !rows.is_empty() {
        format!(r#"<ul class="rows">{rows}</ul>"#)
    } else if page > 1 {
        format!(r#"<p class="empty"><a href="{}">{}</a></p>"#, esc(&activity_url(&filter, show, 1)), esc(text::NEWER))
    } else if show == Show::Files && filter.agent.is_none() && filter.contact.is_none() {
        format!(r#"<p class="empty">{}</p>"#, esc(text::NO_FILES))
    } else if filtered {
        format!(
            r#"<p class="empty">{} <a href="/activity">{}</a></p>"#,
            esc(text::NO_MATCHING_MESSAGES),
            esc(text::SHOW_ALL)
        )
    } else {
        format!(r#"<p class="empty">{}</p>"#, esc(text::NO_MESSAGES))
    };
    let mut paging = String::new();
    if page > 1 && !rows.is_empty() {
        paging.push_str(&format!(
            r#"<a href="{}">{}</a>"#,
            esc(&activity_url(&filter, show, page - 1)),
            esc(text::NEWER)
        ));
    }
    if more {
        paging.push_str(&format!(
            r#"<a href="{}">{}</a>"#,
            esc(&activity_url(&filter, show, page + 1)),
            esc(text::OLDER)
        ));
    }
    let paging = if paging.is_empty() { String::new() } else { format!(r#"<nav class="paging">{paging}</nav>"#) };
    let mut unread = note.map(|n| feedback(&n, true)).unwrap_or_default();
    let apps = shared.store.apps()?;
    let waiting: String = shared
        .store
        .unread_by_agent()?
        .iter()
        .filter(|u| show.messages() && filter.agent.as_ref().is_none_or(|a| *a == u.agent))
        .map(|u| {
            format!(
                r#"<li class="row row--unread"><span class="rowtext">{}</span>{}</li>"#,
                esc(&match apps.iter().any(|a| a.name == u.agent) {
                    true => text::app_not_read_yet(&u.agent, u.count),
                    false => text::not_read_yet(&u.agent, u.count),
                }),
                button_form(
                    "/activity/read",
                    shared.token(),
                    text::MARK_AS_READ,
                    "small secondary",
                    &[("agent", &u.agent), ("upto", &u.upto.to_string())]
                )
            )
        })
        .collect();
    if !waiting.is_empty() {
        unread.push_str(&format!(r#"<ul class="rows">{waiting}</ul>"#));
    }
    let show_filters = filtered || shared.store.count_messages()? > 0 || !list.is_empty();

    Ok(Page {
        nav: Nav::Activity,
        kind: "activity",
        url: activity_url(&filter, show, page),
        live: Some(rev),
        side: true,
        body: format!(
            r#"<section class="card"><h1>{title}</h1>{unread}{filters}{content}{paging}</section>"#,
            title = esc(text::ACTIVITY_TITLE),
            filters = if show_filters { filters } else { String::new() },
        ),
    })
}

async fn activity_item(State(shared): State<Arc<Shared>>, Path(seq): Path<i64>) -> Response {
    render(&shared, activity_item_page(&shared, seq, None))
}

/// The most lines in a conversation on the detail page.
const CONVERSATION_LINES: usize = 100;
/// The start of a message in a conversation line, in characters.
const SNIPPET_CHARS: usize = 120;

/// The first line of a text, cut at [`SNIPPET_CHARS`] characters. Escape before showing.
fn snippet(text: &str) -> String {
    if let Some(says) = between_klopfs(text) {
        return says;
    }
    let line = text.lines().next().unwrap_or("").trim();
    let mut out: String = line.chars().filter(|c| !c.is_control()).take(SNIPPET_CHARS).collect();
    if line.chars().count() > SNIPPET_CHARS || text.trim_end().contains('\n') {
        out.push('…');
    }
    out
}

/// What a message of Klopf to Klopf says, such as a proposal or the answer to a call.
fn between_klopfs(text: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
    let word = |k: &str| v.get(k).and_then(serde_json::Value::as_str);
    match (word("kind"), word("op")) {
        (Some(kind), _) if kind.starts_with("task.") => Some(text::task_message(kind, word("state"))),
        (None, Some(op)) => Some(text::task_call(op, v.get("ok").and_then(serde_json::Value::as_bool))),
        _ => None,
    }
}

pub(super) fn activity_item_page(shared: &Shared, seq: i64, notice: Option<(String, bool)>) -> anyhow::Result<Page> {
    let rev = shared.rev();
    let url = format!("/activity/{seq}");
    let back = format!(r#"<p class="back"><a href="/activity">{}</a></p>"#, esc(text::BACK_TO_ACTIVITY));
    let Some(m) = shared.store.message(seq)? else {
        return Ok(Page {
            nav: Nav::Activity,
            kind: "message",
            url,
            live: None,
            side: true,
            body: format!(r#"<section class="card"><p>{}</p>{back}</section>"#, esc(text::MESSAGE_GONE)),
        });
    };
    let words = MessageWords::new(shared)?;
    let (label, class, reason) = words.label(shared, &m)?;
    let kind = if m.direction.is_in() { "reason hint" } else { "reason" };
    let reason = reason.map(|r| format!(r#"<p class="{kind}">{}</p>"#, esc(&r))).unwrap_or_default();
    let remote = words.remote(&m);
    let (from, to) = if m.direction.is_in() { (remote, m.to_agent.clone()) } else { (m.from_agent.clone(), remote) };
    let mut fields = vec![(text::FIELD_FROM, esc(&from)), (text::FIELD_TO, esc(&to))];
    if m.direction.is_in() {
        fields.push((text::FIELD_RECEIVED, esc(&when(&m.created_at))));
    } else {
        fields.push((text::FIELD_SENT, esc(&when(&m.created_at))));
        if m.state == "done"
            && let Some(done) = &m.done_at
        {
            fields.push((text::FIELD_DONE, esc(&when(done))));
        }
        fields.push((text::FIELD_DEADLINE, esc(&when(&m.deadline))));
    }
    let conversation = shared.store.conversation(&m, CONVERSATION_LINES)?;
    if let Some(r) = &m.reply_to {
        let shown = match shared.store.answered_by(&m)? {
            Some(p) => format!(r#"<a href="/activity/{}"><code>{}</code></a>"#, p.seq, esc(r)),
            None => format!("<code>{}</code>", esc(r)),
        };
        fields.push((text::FIELD_REPLY_TO, shown));
    }
    fields.push((text::FIELD_REQUEST_ID, format!("<code>{}</code>", esc(&m.id))));
    let fields: String = fields.iter().map(|(k, v)| format!("<dt>{}</dt><dd>{v}</dd>", esc(k))).collect();
    let note = if m.direction.is_in() {
        format!(r#"<p class="hint">{}</p>"#, esc(text::UNTRUSTED_NOTE))
    } else {
        String::new()
    };
    let conversation = if conversation.len() > 1 {
        // A chat: own agents on the right, the other side on the left.
        let mut rows = String::new();
        for c in &conversation {
            let (label, class, _) = words.label(shared, c)?;
            let here = c.seq == m.seq;
            let side = if c.direction.is_in() { "in" } else { "out" };
            let who = if c.direction.is_in() { words.remote(c) } else { c.from_agent.clone() };
            let this =
                if here { format!(r#"<span class="this">{}</span>"#, esc(text::THIS_MESSAGE)) } else { String::new() };
            let inner = format!(
                r#"<span class="visually-hidden">{sentence}: </span><span class="body">{snippet}</span>"#,
                sentence = esc(&words.sentence(c)),
                snippet = esc(&snippet(&c.text)),
            );
            let body = if here {
                format!(r#"<div aria-current="true">{inner}</div>"#)
            } else {
                format!(r#"<a href="/activity/{}">{inner}</a>"#, c.seq)
            };
            rows.push_str(&format!(
                r#"<li class="bubble {side}{current}">{body}<span class="meta">{this}<span>{who}</span><span>{ago}</span>{failed}<span class="state {class}">{label}</span></span></li>"#,
                current = if here { " current" } else { "" },
                who = esc(&who),
                failed = super::conversation::failed_mark(c.failed),
                ago = esc(&ago(&c.created_at)),
                label = esc(&label),
            ));
        }
        format!(
            r#"<section class="card"><h2>{title}</h2><ol class="chat conversation">{rows}</ol></section>"#,
            title = esc(text::CONVERSATION)
        )
    } else {
        String::new()
    };
    let brake = run_ui::conversation_section(shared, &m, notice.as_ref())?;

    Ok(Page {
        nav: Nav::Activity,
        kind: "message",
        url,
        live: Some(rev),
        side: true,
        body: format!(
            r#"<section class="card">
<h1>{sentence}</h1>
<p>{failed}<span class="state {class}">{label}</span></p>
{reason}
<pre class="message-text {side}">{text}</pre>
{note}
<dl class="fields">{fields}</dl>
{back}
</section>
{brake}
{conversation}"#,
            sentence = esc(&words.sentence(&m)),
            failed = super::conversation::failed_mark(m.failed),
            side = if m.direction.is_in() { "in" } else { "out" },
            label = esc(&label),
            text = linked(&m.text),
        ),
    })
}
