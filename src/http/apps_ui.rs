//! The page "Apps" under Advanced (SPEC-APPS, "Every surface"): the way in with a guide for
//! each of the three ways, an entry per app, and "Connect an app".
//!
//! A key is on the page once, in the answer to the click that made it. The script keeps it
//! there while the page stays open (`data-keep`); a reload shows none.

use std::{collections::HashMap, sync::Arc};

use axum::{
    Form,
    extract::{Path, Query, State},
    response::Response,
};

use super::{
    html::{Nav, Page, button_form, by_hand, copy_block, esc, feedback, form, switch},
    text,
    ui::{ago, date, linked_contacts, render, save_switch, stale, token_ok},
};
use crate::{
    daemon::{
        Shared, app_files, app_tools,
        apps::{self, Add, Change, DEFAULT_DAYS, DEFAULT_LISTEN, Days, Reach, ReachUpdate, Way},
        linking,
    },
    store::{App, Contact, PERSON},
};

type Fields = Form<HashMap<String, String>>;

/// From where Anthropic calls connectors (SPEC-APPS, "NetBird").
const CLAUDE_CALLS_FROM: &str = "160.79.104.0/21\n153.61.216.0/21";
/// For the guides, until the person has entered an address.
const EXAMPLE_HOST: &str = "klopf.example.org";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    NewKey,
    Disconnect,
}

/// What the page shows beyond what is stored.
#[derive(Default)]
struct View {
    /// The guide the person is looking at.
    way: Option<Way>,
    /// The answer to the form of the way in.
    reach: Option<(String, bool)>,
    /// What "Check the address" found, and whether that is good.
    checked: Option<(String, bool)>,
    /// What was typed there if it failed: where Klopf listens, and the address.
    typed: Option<(String, String)>,
    /// The answer to "Connect an app" if it failed, with the form as typed.
    add: Option<(String, HashMap<String, String>)>,
    /// An app and its new key.
    key: Option<(String, String)>,
    ask: Option<(String, Ask)>,
    /// The switch that was just saved: the app, and a contact or `ask-first`.
    saved: Option<(String, String)>,
    /// The answer to the end date of an app.
    end: Option<(String, (String, bool))>,
    disconnected: Option<String>,
}

pub(super) async fn apps_get(State(shared): State<Arc<Shared>>, Query(q): Query<HashMap<String, String>>) -> Response {
    let way = q.get("way").and_then(|w| Way::parse(w));
    render(&shared, page(&shared, View { way, ..Default::default() }))
}

fn page(shared: &Shared, view: View) -> anyhow::Result<Page> {
    let rev = shared.rev();
    if !linking::is_set_up(shared)? {
        return Ok(super::klopf_ui::first_start(shared.token(), None, None, None));
    }
    let reach = apps::reach(shared)?;
    let all = shared.store.apps()?;
    let linked = linked_contacts(shared)?;

    let mut body = format!(r#"<h1 class="visually-hidden">{}</h1>"#, esc(text::NAV_APPS));
    if let Some(name) = &view.disconnected {
        let gone = feedback(&text::apps_disconnected(name), true);
        body.push_str(&format!(r#"<section class="card">{gone}</section>"#));
    }
    body.push_str(&way_in(shared, &view, &reach, !all.is_empty()));
    for a in &all {
        body.push_str(&app_card(shared, &view, &reach, a, &linked, all.len() == 1)?);
    }
    body.push_str(&add_card(shared, &view, &linked, all.is_empty(), reach.on)?);
    let url = match (view.way, &view.key) {
        (Some(w), _) => format!("/apps?way={}", w.as_str()),
        // The page goes to what to enter in the app.
        (None, Some((name, _))) => format!("/apps#app-{name}"),
        (None, None) => "/apps".into(),
    };
    Ok(Page { nav: Nav::Apps, kind: "apps", url, live: Some(rev), side: true, body })
}

// ---------- the way in ----------

fn state_line(reach: &Reach) -> String {
    match (reach.on, reach.state.as_str()) {
        (false, _) => text::APPS_CLOSED.into(),
        (_, "listening") => text::apps_open(reach.address.as_deref()),
        _ => text::apps_not_yet(reach.reason.as_deref()),
    }
}

fn way_in(shared: &Shared, view: &View, reach: &Reach, has_apps: bool) -> String {
    let token = shared.token();
    let stored = reach.way.as_deref().and_then(Way::parse);
    let way = view.way.or(stored);
    let mut s = String::new();
    if !has_apps {
        s.push_str(&format!(r#"<p class="lead">{}</p>"#, esc(text::APPS_LEAD)));
    }
    if let Some(connector) = &reach.connector {
        s.push_str(&switch("/apps/on", token, &[], text::APPS_SWITCH, reach.on, false, false));
        s.push_str(&format!(r#"<p class="hint">{}</p>"#, esc(text::APPS_SWITCH_HINT)));
        s.push_str(&copy_block(text::APP_ENTER_ADDRESS, connector));
        if reach.on {
            s.push_str(&format!(r#"<p class="hint">{}</p>"#, esc(&text::apps_listens(&reach.listen))));
        }
    }
    if reach.wrong_keys > 0 {
        s.push_str(&format!(r#"<p class="hint warn">{}</p>"#, esc(&text::apps_wrong_keys(reach.wrong_keys))));
    }
    let ways: String = Way::ALL
        .into_iter()
        .map(|w| {
            let current = if way == Some(w) { r#" aria-current="true""# } else { "" };
            format!(r#"<a class="pill" href="/apps?way={}#ways"{current}>{}</a>"#, w.as_str(), esc(text::apps_way(w)))
        })
        .collect();
    let saved = view.reach.as_ref().map(|(m, ok)| feedback(m, *ok)).unwrap_or_default();
    let mut setting = format!(
        r#"<div id="ways"><h3>{}</h3><p class="hint">{}</p><div class="actions ways">{ways}</div></div>"#,
        esc(text::APPS_WHICH_WAY),
        esc(text::APPS_WHICH_WAY_HINT)
    );
    if let Some(way) = way {
        setting.push_str(&guide(shared, view, reach, way, stored));
    }
    let failed = view.typed.is_some();
    if failed {
        setting.push_str(&saved);
    } else {
        s.push_str(&saved);
    }
    if let Some(connector) = reach.connector.as_ref().filter(|_| reach.on) {
        let curl = format!("curl -s -o /dev/null -w '%{{http_code}}\\n' -X POST {connector}");
        let answer = view.checked.as_ref().map(|(m, ok)| feedback(m, *ok)).unwrap_or_default();
        s.push_str(&format!(
            r#"<div id="way-check"><h3>{}</h3><p class="hint">{}</p><div class="actions">{}</div>{answer}<details class="fold-in" id="way-check-elsewhere"><summary>{}</summary><p class="hint">{}</p>{}</details></div>"#,
            esc(text::APPS_CHECK_TITLE),
            esc(text::APPS_CHECK),
            button_form("/apps/check", token, text::APPS_CHECK_NOW, "", &[]),
            esc(text::APPS_CHECK_FROM),
            esc(text::APPS_CHECK_ELSEWHERE),
            copy_block(text::APPS_COMMAND, &curl)
        ));
    }
    // While there is no address, the steps to one are what the card is for.
    if reach.connector.is_some() {
        s.push_str(&format!(
            r#"<details class="fold-in" id="way-change"{}><summary>{}</summary>{setting}</details>"#,
            if view.way.is_some() || failed { " open" } else { "" },
            esc(text::APPS_CHANGE_ADDRESS),
        ));
    } else {
        s.push_str(&setting);
    }
    // Once it stands, one line says so. It opens for what needs the person.
    let open =
        reach.state != "listening" || !has_apps || view.way.is_some() || view.reach.is_some() || view.checked.is_some();
    format!(
        r#"<details class="card fold" id="way-in"{}><summary><h2>{}</h2><span class="visibility">{}</span></summary>
{s}
</details>"#,
        if open { " open" } else { "" },
        esc(if has_apps { text::APPS_WAY_IN } else { text::APPS_STEP_ADDRESS }),
        esc(&state_line(reach)),
    )
}

/// Where Klopf listens for this way, unless the person has said it already.
fn listen_for(way: Way, stored: Option<Way>, reach: &Reach, vpn: Option<&str>) -> String {
    let port = reach.listen.rsplit(':').next().unwrap_or("7560");
    if stored == Some(way) || (stored.is_none() && reach.listen != DEFAULT_LISTEN) {
        return reach.listen.clone();
    }
    match way {
        Way::NetBird => vpn.map(|ip| format!("{ip}:{port}")).unwrap_or_default(),
        _ => format!("127.0.0.1:{port}"),
    }
}

fn guide(shared: &Shared, view: &View, reach: &Reach, way: Way, stored: Option<Way>) -> String {
    let found: Vec<String> = apps::own_addresses(shared).iter().map(|ip| ip.to_string()).collect();
    // NetBird gives its computers addresses from 100.64.0.0/10 unless one changed that.
    let vpn = found.iter().find(|ip| {
        ip.parse::<std::net::Ipv4Addr>().is_ok_and(|v4| v4.octets()[0] == 100 && (64..128).contains(&v4.octets()[1]))
    });
    let typed = view.typed.clone();
    let listen = listen_for(way, stored, reach, vpn.map(String::as_str));
    let (typed_listen, typed_address) = typed.unwrap_or_else(|| {
        // The address of another way would be wrong here.
        let address = reach.address.clone().filter(|_| stored.is_none() || stored == Some(way));
        (listen.clone(), address.unwrap_or_default())
    });
    let port: u16 = listen.rsplit(':').next().and_then(|p| p.parse().ok()).unwrap_or(7560);
    let at = if listen.is_empty() { DEFAULT_LISTEN } else { &listen };
    let host = typed_address.strip_prefix("https://").filter(|h| !h.is_empty()).unwrap_or(EXAMPLE_HOST);

    let p = |t: &str| format!("<p>{}</p>", esc(t));
    let hint = |t: &str| format!(r#"<p class="hint">{}</p>"#, esc(t));
    let steps: Vec<String> = match way {
        Way::Tailscale => {
            let run = format!("tailscale funnel --bg --https=443 http://{at}");
            vec![
                format!(
                    "{}{}{}{}",
                    p(text::APPS_TAILSCALE_RUN),
                    copy_block(text::APPS_COMMAND, &run),
                    hint(text::APPS_TAILSCALE_OFF),
                    hint(text::APPS_TAILSCALE_MAC)
                ),
                p(text::APPS_TAILSCALE_ENTER),
            ]
        }
        Way::NetBird => vec![
            p(&text::apps_netbird_listen(vpn.map(String::as_str))),
            p(text::APPS_NETBIRD_SERVICE),
            p(&text::apps_netbird_target(port)),
            p(text::APPS_NETBIRD_AUTH),
            format!("{}{}", p(text::APPS_NETBIRD_ACCESS), copy_block(text::APPS_ADDRESSES, CLAUDE_CALLS_FROM)),
            p(text::APPS_NETBIRD_ENTER),
        ],
        Way::Own => {
            let caddy = format!("{host} {{\n    reverse_proxy {at}\n}}");
            let nginx = format!(
                "server {{\n    listen 443 ssl;\n    server_name {host};\n    \
                 # ssl_certificate and ssl_certificate_key as for your other sites\n\n    \
                 location / {{\n        proxy_pass http://{at};\n        proxy_set_header Host $host;\n        \
                 proxy_buffering off;\n        proxy_read_timeout 60s;\n    }}\n}}"
            );
            let ssh = format!("ssh -N -R 127.0.0.1:{port}:{at} <account>@<server>");
            vec![
                p(text::APPS_OWN_NAME),
                format!(
                    r#"{}{}<details id="way-nginx"><summary>{}</summary>{}</details>"#,
                    p(text::APPS_OWN_PROXY),
                    copy_block("Caddyfile", &caddy),
                    esc(text::APPS_OWN_NGINX),
                    copy_block("nginx", &nginx)
                ),
                format!("{}{}", p(text::APPS_OWN_ELSEWHERE), copy_block(text::APPS_COMMAND, &ssh)),
                p(text::APPS_OWN_ENTER),
            ]
        }
    };
    let steps: String = steps.iter().map(|s| format!("<li>{s}</li>")).collect();
    let options: String = found.iter().map(|ip| format!(r#"<option value="{}">"#, esc(&listen_at(ip, port)))).collect();
    format!(
        r#"<p class="hint warn">{reads}</p>
<ol class="steps">{steps}</ol>
{form}"#,
        reads = esc(text::apps_who_reads(way)),
        form = form(
            "/apps/reach",
            shared.token(),
            &format!(
                r#"<input type="hidden" name="way" value="{way}">
<label for="app-listen">{listen_label}</label>
<input id="app-listen" name="listen" value="{typed_listen}" required list="app-listens" placeholder="{DEFAULT_LISTEN}" autocomplete="off" autocapitalize="none" spellcheck="false" aria-describedby="app-listen-hint">
<datalist id="app-listens">{options}</datalist>
<p class="hint" id="app-listen-hint">{listen_hint}</p>
<label for="app-address">{address_label}</label>
<input id="app-address" name="address" value="{typed_address}" required inputmode="url" placeholder="https://{EXAMPLE_HOST}" autocomplete="off" autocapitalize="none" spellcheck="false">
<p class="app-save"><button>{button}</button></p>"#,
                way = way.as_str(),
                listen_label = esc(text::APPS_LISTEN_LABEL),
                typed_listen = esc(&typed_listen),
                listen_hint = esc(&text::apps_listen_hint(&found)),
                address_label = esc(text::APPS_ADDRESS_LABEL),
                typed_address = esc(&typed_address),
                button = esc(if reach.on { text::SAVE } else { text::APPS_SAVE_AND_OPEN }),
            )
        ),
    )
}

fn listen_at(ip: &str, port: u16) -> String {
    if ip.contains(':') { format!("[{ip}]:{port}") } else { format!("{ip}:{port}") }
}

/// `POST /apps/reach`: where Klopf listens and its address on the internet. Opens the way in.
pub(super) async fn reach(State(shared): State<Arc<Shared>>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let get = |k: &str| f.get(k).map(|v| v.trim().to_owned()).unwrap_or_default();
    let update = ReachUpdate {
        on: Some(true),
        address: Some(get("address")),
        listen: Some(get("listen")),
        way: Some(get("way")),
    };
    let view = match apps::set_reach(&shared, &update).await {
        // Opened for what it says; the line above says what Klopf does now.
        Ok(Ok(_)) => View { reach: Some((text::SAVED.into(), true)), ..Default::default() },
        Ok(Err(e)) => View {
            way: Way::parse(&get("way")),
            reach: Some((e.to_string(), false)),
            typed: Some((get("listen"), get("address"))),
            ..Default::default()
        },
        Err(e) => return render(&shared, Err(e)),
    };
    render(&shared, page(&shared, view))
}

/// `POST /apps/on`: the switch. The apps and their keys stay either way.
pub(super) async fn on(State(shared): State<Arc<Shared>>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let update = ReachUpdate { on: Some(f.contains_key("visible")), ..Default::default() };
    let view = match apps::set_reach(&shared, &update).await {
        Ok(Ok(_)) => View::default(),
        Ok(Err(e)) => View { reach: Some((e.to_string(), false)), ..Default::default() },
        Err(e) => return render(&shared, Err(e)),
    };
    render(&shared, page(&shared, view))
}

/// `POST /apps/check`: calls the person's own address once and says what answered.
pub(super) async fn check(State(shared): State<Arc<Shared>>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let checked = async {
        let reach = apps::reach(&shared)?;
        let Some(connector) = reach.connector.as_deref().filter(|_| reach.on) else { return Ok(None) };
        let answer = apps::check(connector).await?;
        anyhow::Ok(Some((text::apps_checked(answer, &reach.listen), answer == apps::Answered::Klopf)))
    };
    let view = checked.await.map(|checked| View { checked, ..Default::default() });
    render(&shared, view.and_then(|v| page(&shared, v)))
}

// ---------- an app ----------

/// A secret with a Copy button: its beginning and its end are shown.
fn secret_block(label: &str, value: &str) -> String {
    let end = &value[value.len().saturating_sub(4)..];
    let start = value.find(apps::KEY_PREFIX).map_or(0, |i| i + apps::KEY_PREFIX.len());
    format!(
        r#"<div class="copyblock"><div class="copyhead"><span class="muted">{label}</span> <button type="button" class="small secondary" data-copy="{full}" data-copied="{copied}" aria-label="{copy}: {label}">{copy}</button></div><pre><code>{shown}</code></pre></div>{by_hand}"#,
        label = esc(label),
        full = esc(value),
        copied = esc(text::COPIED),
        copy = esc(text::COPY),
        shown = esc(&format!("{}...{end}", &value[..start])),
        by_hand = by_hand(label, value),
    )
}

/// What to enter in Claude, with the key. It is shown once.
fn enter(reach: &Reach, key: &str) -> String {
    let p = |t: &str| format!("<p>{}</p>", esc(t));
    let address = match &reach.connector {
        Some(c) => format!("{}{}", p(text::APPS_ENTER_URL), copy_block(text::APP_ENTER_ADDRESS, c)),
        None => p(text::APPS_ENTER_NO_URL),
    };
    format!(
        r#"<h3>{title}</h3><p class="hint warn">{once}</p><ol class="steps"><li>{open}</li><li>{address}</li><li>{api}{key}{other}{bearer}</li><li>{allow}</li></ol>"#,
        title = esc(text::APPS_ENTER_TITLE),
        once = esc(text::APP_KEY_ONCE),
        open = p(text::APPS_ENTER_OPEN),
        api = p(text::APPS_ENTER_API_KEY),
        other = p(text::APPS_ENTER_OTHER),
        bearer = secret_block(text::APPS_ENTER_BEARER, &format!("Bearer {key}")),
        key = secret_block(text::APPS_ENTER_KEY, key),
        allow = p(text::APPS_ENTER_ALLOW),
    )
}

fn days_fields(id: &str, label: &str, days: &str, no_end: bool) -> String {
    format!(
        r#"<label for="days-{id}">{label}</label>
<div class="inline app-days"><input id="days-{id}" name="days" value="{days}" inputmode="numeric" size="5"> <label class="check"><input type="checkbox" name="no_end" value="1"{checked}> {no_end}</label></div>"#,
        id = esc(id),
        label = esc(label),
        days = esc(days),
        checked = if no_end { " checked" } else { "" },
        no_end = esc(text::APPS_NO_END),
    )
}

fn days_of(f: &HashMap<String, String>) -> Result<Days, String> {
    if f.contains_key("no_end") {
        return Ok(None);
    }
    let typed = f.get("days").map(|d| d.trim()).unwrap_or_default();
    typed.parse::<u32>().map(Some).map_err(|_| text::APP_BAD_DAYS.to_owned())
}

fn app_card(
    shared: &Shared,
    view: &View,
    reach: &Reach,
    a: &App,
    linked: &[Contact],
    only_one: bool,
) -> anyhow::Result<String> {
    let token = shared.token();
    let post = |action: &str| format!("/apps/{}/{action}", a.name);
    let saved = |what: &str| view.saved.as_ref().is_some_and(|(n, w)| *n == a.name && w == what);
    let known = apps::contacts_of(shared, &a.name)?;
    let names: Vec<String> = known.iter().map(|c| c.told_apart(linked)).collect();
    let ended = a.ended(&crate::proto::msg::now());

    let mut called = text::apps_called(&a.provider, a.last_used_at.as_deref().map(ago).as_deref());
    if !reach.on {
        called = format!("{called} {}", text::APPS_WAY_CLOSED);
    }
    let key = match &view.key {
        Some((name, key)) if *name == a.name => enter(reach, key),
        _ => String::new(),
    };
    let folders = app_files::folders(shared, &a.name)?;
    let mut ticks = String::new();
    if linked.is_empty() {
        ticks.push_str(&format!(r#"<p class="hint">{}</p>"#, esc(text::NO_CONTACTS_TO_SHOW)));
    } else {
        for c in linked {
            let on = known.iter().any(|k| k.device_id == c.device_id);
            let mut shown: String = folders
                .iter()
                .filter(|g| g.contact == c.device_id)
                .map(|g| {
                    let agent = Some(g.peer_agent.as_str()).filter(|a| *a != PERSON);
                    let label = text::apps_folder(&g.label, agent, g.expires_at.as_deref().map(date).as_deref());
                    format!("<li>{}</li>", esc(&label))
                })
                .collect();
            let tools = if on { app_tools::offered(shared, c)?.len() } else { 0 };
            if tools > 0 {
                shown.push_str(&format!("<li>{}</li>", esc(&text::apps_tools(tools, &c.display_name()))));
            }
            ticks.push_str(&format!(
                "<li>{}{}</li>",
                switch(
                    &post("contact"),
                    token,
                    &[("contact", &c.device_id)],
                    &c.told_apart(linked),
                    on,
                    false,
                    saved(&c.device_id)
                ),
                if shown.is_empty() { String::new() } else { format!(r#"<ul class="app-folders">{shown}</ul>"#) }
            ));
        }
        ticks = format!(r#"<ul class="switches">{ticks}</ul>"#);
    }
    let day = a.expires_at.as_deref().map(date);
    let end_line = text::apps_key_ends(day.as_deref(), ended);
    let end = view.end.as_ref().filter(|(n, _)| *n == a.name).map(|(_, answer)| answer);
    let asked = view.ask.as_ref().filter(|(n, _)| *n == a.name).map(|(_, ask)| *ask);
    let ask = asked.map_or(String::new(), |ask| {
        let (question, action, yes) = match ask {
            Ask::NewKey => (text::apps_ask_new_key(&a.name), "key", text::APPS_YES_NEW_KEY),
            Ask::Disconnect => (text::apps_ask_disconnect(&a.name), "disconnect", text::APPS_YES_DISCONNECT),
        };
        format!(
            r#"<div class="ask" role="alert"><p>{}</p><div class="actions">{} <a class="button secondary" href="/apps#app-{}" data-swap>{}</a></div></div>"#,
            esc(&question),
            button_form(&post(action), token, yes, "danger", &[("step", "do")]),
            esc(&a.name),
            esc(text::CANCEL),
        )
    });
    let touched =
        !key.is_empty() || asked.is_some() || end.is_some() || view.saved.as_ref().is_some_and(|(n, _)| *n == a.name);
    Ok(format!(
        r#"<details class="card fold app-card" id="app-{name}"{open}>
<summary><h2>{name}</h2><span class="visibility">{summary}</span></summary>
<p class="app-called">{called}</p>
<div id="key-{name}" data-keep>{key}</div>
<h3>{contacts_title}</h3>
{ticks}
<p class="hint">{contacts_hint}</p>
{ask_first}
<p class="hint">{ask_first_hint}</p>
<p class="{end_class}">{end_line}</p>
<details class="fold-in" id="end-{name}"{end_open}><summary>{end_title}</summary>{end_form}{end_answer}</details>
<div class="actions">{new_key}{disconnect}</div>
{ask}
</details>"#,
        name = esc(&a.name),
        open = if touched || only_one || ended { " open" } else { "" },
        summary = esc(&text::apps_summary(&a.provider, &names)),
        called = esc(&called),
        contacts_title = esc(text::APPS_CONTACTS),
        contacts_hint = esc(text::APPS_CONTACTS_HINT),
        ask_first =
            switch(&post("ask-first"), token, &[], text::APPS_ASK_FIRST, a.ask_first, false, saved("ask-first")),
        ask_first_hint = esc(text::APPS_ASK_FIRST_HINT),
        end_class = if ended { "hint warn" } else { "app-end" },
        end_line = esc(&end_line),
        end_open = if end.is_some() { " open" } else { "" },
        end_title = esc(text::APPS_END_TITLE),
        end_form = form(
            &post("end"),
            token,
            &format!(
                "{}<p class=\"app-save\"><button class=\"secondary\">{}</button></p>",
                days_fields(&a.name, text::APPS_DAYS_FROM_TODAY, &DEFAULT_DAYS.to_string(), false),
                esc(text::SAVE)
            )
        ),
        end_answer = end.map(|(m, ok)| feedback(m, *ok)).unwrap_or_default(),
        new_key = button_form(&post("key"), token, text::APPS_NEW_KEY, "secondary", &[("step", "ask")]),
        disconnect = button_form(&post("disconnect"), token, text::APPS_DISCONNECT, "secondary", &[("step", "ask")]),
    ))
}

/// `POST /apps/{name}/{action}`.
pub(super) async fn change(
    State(shared): State<Arc<Shared>>,
    Path((name, action)): Path<(String, String)>,
    Form(f): Fields,
) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let sure = f.get("step").map(String::as_str) == Some("do");
    let view = (|| {
        if !shared.store.is_app(&name)? {
            return Ok(View::default());
        }
        anyhow::Ok(match action.as_str() {
            "contact" => {
                let contact = f.get("contact").cloned().unwrap_or_default();
                let known = save_switch(&shared, &name, &contact, f.contains_key("visible"))?;
                View { saved: known.then_some((name, contact)), ..Default::default() }
            }
            "ask-first" => {
                let change = Change { ask_first: Some(f.contains_key("visible")), ..Default::default() };
                let done = apps::change(&shared, &name, &change)?.is_ok();
                View { saved: done.then_some((name, action)), ..Default::default() }
            }
            "end" => {
                let answer = match days_of(&f) {
                    Ok(days) => apps::change(&shared, &name, &Change { days: Some(days), ..Default::default() })?
                        .map(|_| text::SAVED.to_owned())
                        .map_err(|e| e.to_string()),
                    Err(e) => Err(e),
                };
                let ok = answer.is_ok();
                let sentence = answer.unwrap_or_else(|e| e);
                View { end: Some((name, (sentence, ok))), ..Default::default() }
            }
            "key" if sure => match apps::renew_key(&shared, &name)? {
                Ok(new) => View { key: Some((name, new.key)), ..Default::default() },
                Err(_) => View::default(),
            },
            "key" => View { ask: Some((name, Ask::NewKey)), ..Default::default() },
            "disconnect" if sure => {
                let gone = apps::remove(&shared, &name)?;
                View { disconnected: gone.then_some(name), ..Default::default() }
            }
            "disconnect" => View { ask: Some((name, Ask::Disconnect)), ..Default::default() },
            _ => View::default(),
        })
    })();
    render(&shared, view.and_then(|v| page(&shared, v)))
}

// ---------- connect an app ----------

fn free_name(shared: &Shared) -> anyhow::Result<String> {
    let mut name = "claude-app".to_owned();
    for n in 2..100 {
        if shared.store.agent(&name)?.is_none() {
            break;
        }
        name = format!("claude-app-{n}");
    }
    Ok(name)
}

/// A tick for each contact, named `contact-<device ID>`.
fn contact_ticks(linked: &[Contact], on: impl Fn(&str) -> bool) -> String {
    let rows: String = linked
        .iter()
        .map(|c| {
            let field = format!("contact-{}", c.device_id);
            format!(
                r#"<li><label class="check"><input type="checkbox" name="{}" value="1"{}> {}</label></li>"#,
                esc(&field),
                if on(&field) { " checked" } else { "" },
                esc(&c.told_apart(linked))
            )
        })
        .collect();
    format!(r#"<ul class="switches">{rows}</ul>"#)
}

fn add_card(shared: &Shared, view: &View, linked: &[Contact], first: bool, reached: bool) -> anyhow::Result<String> {
    let typed = view.add.as_ref().map(|(_, f)| f);
    let get = |k: &str| typed.and_then(|f| f.get(k)).cloned();
    let name = match get("name") {
        Some(n) => n,
        None => free_name(shared)?,
    };
    let ask_first = typed.is_some_and(|f| f.contains_key("ask_first"));
    let contacts = if linked.is_empty() {
        format!(r#"<p class="hint">{}</p>"#, esc(text::NO_CONTACTS_TO_SHOW))
    } else {
        contact_ticks(linked, |field| typed.is_some_and(|f| f.contains_key(field)))
    };
    Ok(format!(
        r#"<details class="card fold" id="add-app"{open}><summary><h2>{title}</h2></summary>
{after}{form}
{answer}
</details>"#,
        open = if (first && reached) || view.add.is_some() { " open" } else { "" },
        title = esc(if first { text::APPS_STEP_ADD } else { text::APPS_ADD_TITLE }),
        after =
            if reached { String::new() } else { format!(r#"<p class="hint warn">{}</p>"#, esc(text::APPS_ADD_AFTER)) },
        answer = view.add.as_ref().map(|(m, _)| feedback(m, false)).unwrap_or_default(),
        form = form(
            "/apps/add",
            shared.token(),
            &format!(
                r#"<h3 id="app-which">{which}</h3>
<div class="radios" role="radiogroup" aria-labelledby="app-which"><label class="radio"><input type="radio" name="provider" value="claude" checked> Claude</label> <label class="radio"><input type="radio" name="provider" value="chatgpt" disabled> {chatgpt}</label></div>
<label for="app-name">{name_label}</label>
<input id="app-name" name="name" value="{name}" required maxlength="32" pattern="[a-z0-9][a-z0-9\-]{{0,31}}" autocomplete="off" autocapitalize="none" spellcheck="false" aria-describedby="app-name-hint">
<p class="hint" id="app-name-hint">{name_hint}</p>
<h3>{contacts_title}</h3>
{contacts}
<p class="hint">{contacts_hint}</p>
<label class="check"><input type="checkbox" name="ask_first" value="1"{ask_first}> {ask_first_label}</label>
<p class="hint">{ask_first_hint}</p>
{days}
<p class="app-save"><button>{button}</button></p>"#,
                which = esc(text::APPS_ADD_WHICH),
                chatgpt = esc(text::APPS_ADD_CHATGPT),
                name_label = esc(text::APPS_ADD_NAME),
                name = esc(&name),
                name_hint = esc(text::APPS_ADD_NAME_HINT),
                contacts_title = esc(text::APPS_CONTACTS),
                contacts_hint = esc(text::APPS_CONTACTS_HINT),
                ask_first = if ask_first { " checked" } else { "" },
                ask_first_label = esc(text::APPS_ASK_FIRST),
                ask_first_hint = esc(text::APPS_ASK_FIRST_HINT),
                days = days_fields(
                    "new",
                    text::APPS_DAYS,
                    &get("days").unwrap_or_else(|| DEFAULT_DAYS.to_string()),
                    typed.is_some_and(|f| f.contains_key("no_end"))
                ),
                button = esc(text::APPS_ADD_BUTTON),
            )
        ),
    ))
}

/// "Connect", short, for the card of "Ask Klopf": only whom the app is for. The rest is as the
/// page suggests it, and the page shows the key.
pub(super) fn short_form(shared: &Shared, linked: &[Contact]) -> anyhow::Result<String> {
    if linked.is_empty() {
        return Ok(format!(r#"<p class="quiet">{}</p>"#, esc(text::NO_CONTACTS_TO_SHOW)));
    }
    let name = free_name(shared)?;
    let fields = format!(
        r#"<input type="hidden" name="provider" value="claude"><input type="hidden" name="name" value="{}"><input type="hidden" name="days" value="{DEFAULT_DAYS}"><p>{}</p>{}<p class="quiet">{}</p><p class="app-save"><button class="pill pill--primary">{}</button></p>"#,
        esc(&name),
        esc(text::APPS_CONTACTS),
        contact_ticks(linked, |_| false),
        esc(text::APPS_CONTACTS_HINT),
        esc(text::CHAT_APPS_CONNECT),
    );
    Ok(form("/apps/add", shared.token(), &fields))
}

/// `POST /apps/add`.
pub(super) async fn add(State(shared): State<Arc<Shared>>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let contacts: Vec<String> = f.keys().filter_map(|k| k.strip_prefix("contact-")).map(str::to_owned).collect();
    let added = (|| {
        let days = match days_of(&f) {
            Ok(d) => d,
            Err(e) => return Ok(Err(e)),
        };
        let get = |k: &str| f.get(k).map(String::as_str).unwrap_or_default();
        let new = Add {
            name: get("name"),
            provider: get("provider"),
            contacts: &contacts,
            ask_first: f.contains_key("ask_first"),
            days,
        };
        anyhow::Ok(apps::add(&shared, &new)?.map_err(|e| e.to_string()))
    })();
    let view = added.map(|a| match a {
        Ok(new) => View { key: Some((new.app.name, new.key)), ..Default::default() },
        Err(e) => View { add: Some((e, f)), ..Default::default() },
    });
    render(&shared, view.and_then(|v| page(&shared, v)))
}
