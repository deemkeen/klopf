//! Small helpers for server-rendered HTML. Every value goes through [`esc`] on its way into a page.

use super::{api::Status, text};

/// Escapes text for HTML element content and quoted attribute values.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// The first 8 characters of a device ID.
pub fn short(id: &str) -> &str {
    &id[..id.len().min(8)]
}

/// A long value shortened for display: `http://klopf.localhost:7557/i#3f9a...k7qm`.
/// The full value is only reachable through Copy.
pub fn abbreviate(value: &str) -> String {
    let cut = value.find('#').map(|i| i + 1).or_else(|| value.find(':').map(|i| i + 1)).unwrap_or(0);
    let (head, tail) = value.split_at(cut);
    if tail.len() <= 12 {
        return value.to_owned();
    }
    format!("{head}{}...{}", &tail[..4], &tail[tail.len() - 4..])
}

/// A shortened value with a Copy button that copies the whole value.
pub fn copy_line(label: &str, value: &str) -> String {
    format!(
        r#"<div class="copyline"><code title="{label}">{shown}</code> <button type="button" class="small secondary" data-copy="{full}" data-copied="{copied}" aria-label="{copy}: {label}">{copy}</button></div>"#,
        label = esc(label),
        shown = esc(&abbreviate(value)),
        full = esc(value),
        copy = esc(text::COPY),
        copied = esc(text::COPIED),
    )
}

/// A value shown in full, such as a command or a configuration, with a Copy button.
pub fn copy_block(label: &str, value: &str) -> String {
    format!(
        r#"<div class="copyblock"><div class="copyhead"><span class="muted">{label}</span> <button type="button" class="small secondary" data-copy="{full}" data-copied="{copied}" aria-label="{copy}: {label}">{copy}</button></div><pre><code>{full}</code></pre></div>"#,
        label = esc(label),
        full = esc(value),
        copy = esc(text::COPY),
        copied = esc(text::COPIED),
    )
}

/// A switch: a checkbox that saves at once with the script, and a Save button without it.
pub fn switch(
    action: &str,
    token: &str,
    hidden: &[(&str, &str)],
    label: &str,
    on: bool,
    disabled: bool,
    saved: bool,
) -> String {
    let fields: String =
        hidden.iter().map(|(k, v)| format!(r#"<input type="hidden" name="{}" value="{}">"#, esc(k), esc(v))).collect();
    let dis = if disabled { " disabled" } else { "" };
    let saved = if saved {
        format!(r#" <span class="feedback ok" role="status">{}</span>"#, esc(text::SAVED))
    } else {
        String::new()
    };
    form(
        action,
        token,
        &format!(
            r#"{fields}<label class="check"><input type="checkbox" name="visible" value="1"{checked}{dis} data-autosubmit> {label}</label> <button class="small nojs"{dis}>{save}</button>{saved}"#,
            checked = if on { " checked" } else { "" },
            label = esc(label),
            save = esc(text::SAVE),
        ),
    )
}

/// A device ID as its first 8 characters, with a Copy button for the full ID.
pub fn id_line(id: &str) -> String {
    format!(
        r#"<code>{short}</code> <button type="button" class="small secondary" data-copy="{full}" data-copied="{copied}" aria-label="{copy}: {short}">{copy}</button>"#,
        short = esc(short(id)),
        full = esc(id),
        copy = esc(text::COPY),
        copied = esc(text::COPIED),
    )
}

/// Up to two initials for a name, for its avatar. Text from another device: escape it.
pub fn initials(name: &str) -> String {
    let mut out: String = name
        .split_whitespace()
        .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    if out.is_empty() {
        out = name.chars().filter(|c| c.is_alphanumeric()).take(2).flat_map(char::to_uppercase).collect();
    }
    if out.is_empty() { "?".into() } else { out }
}

/// A round avatar with initials. `extra` adds classes such as `knocking` or `large`.
pub fn avatar(name: &str, extra: &str) -> String {
    let class = if extra.is_empty() { "avatar".to_owned() } else { format!("avatar {extra}") };
    format!(r#"<span class="{class}" aria-hidden="true">{}</span>"#, esc(&initials(name)))
}

/// The direction of a message: an arrow out of the door, or into it.
pub fn direction(incoming: bool) -> &'static str {
    if incoming {
        r#"<span class="dir in" aria-hidden="true"><svg viewBox="0 0 16 16"><path d="M12 4 4 12M4 6v6h6"/></svg></span>"#
    } else {
        r#"<span class="dir out" aria-hidden="true"><svg viewBox="0 0 16 16"><path d="M4 12 12 4M6 4h6v6"/></svg></span>"#
    }
}

/// The door knocker: the Klopf mark.
pub const KNOCKER: &str = r#"<svg class="knocker" id="knocker" viewBox="0 0 24 24" aria-hidden="true"><rect class="plate" x="8.5" y="1.5" width="7" height="6" rx="2"/><circle class="ring" cx="12" cy="14.5" r="6.2"/></svg>"#;

/// A POST form carrying the page token, so a form works without the script.
pub fn form(action: &str, token: &str, inner: &str) -> String {
    format!(
        r#"<form method="post" action="{}"><input type="hidden" name="token" value="{}">{inner}</form>"#,
        esc(action),
        esc(token)
    )
}

/// A one-button form.
pub fn button_form(action: &str, token: &str, label: &str, class: &str, hidden: &[(&str, &str)]) -> String {
    let fields: String =
        hidden.iter().map(|(k, v)| format!(r#"<input type="hidden" name="{}" value="{}">"#, esc(k), esc(v))).collect();
    form(action, token, &format!(r#"{fields}<button class="{}">{}</button>"#, esc(class), esc(label)))
}

/// A sentence that answers an action, shown next to the control that caused it.
pub fn feedback(message: &str, ok: bool) -> String {
    let class = if ok { "feedback ok" } else { "feedback bad" };
    format!(r#"<p class="{class}" role="status">{}</p>"#, esc(message))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    None,
    Home,
    Contacts,
    Agents,
    Tasks,
    Activity,
}

pub struct Page {
    pub nav: Nav,
    /// Shown in `<main data-page>`; the script uses it.
    pub kind: &'static str,
    /// The address this content belongs to. The script puts it in the address bar after a form.
    pub url: String,
    /// Whether the script reloads the content when something changes.
    pub live: bool,
    /// Whether to show the top bar. Not on the first-run form.
    pub top_bar: bool,
    pub body: String,
}

/// A page of the portal. `side` is the side list; without it, as on the first-run form, the
/// page is one column.
pub fn layout(status: &Status, token: &str, page: &Page, side: Option<&str>) -> String {
    let badges = status.pending_knocks + status.unread + status.waiting();
    let title = if badges > 0 { format!("({badges}) {}", text::BRAND) } else { text::BRAND.to_owned() };
    let top = if page.top_bar { top_bar(status, page.nav) } else { String::new() };
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="klopf-token" content="{token}">
<title>{title}</title>
<link rel="preload" href="/static/fonts/BricolageGrotesque.ttf" as="font" type="font/ttf" crossorigin>
<link rel="stylesheet" href="/static/app.css">
<script src="/static/theme.js"></script>
<script src="/static/app.js" defer></script>
</head>
<body>
<div class="app{single}">
{side}<div class="main">
{top}
<main id="main" data-page="{kind}" data-url="{url}"{live}>
{body}
</main>
</div>
</div>
</body>
</html>
"#,
        token = esc(token),
        title = esc(&title),
        kind = esc(page.kind),
        url = esc(&page.url),
        live = if page.live { " data-live" } else { "" },
        body = page.body,
        single = if side.is_some() { "" } else { " app--single" },
        side = side
            .map(|s| format!(r#"<nav class="side" id="side" aria-label="{}">{s}</nav>"#, esc(text::SIDE_HEADING)))
            .unwrap_or_default(),
    )
}

/// The colors switch: Auto, Light, Dark. Hidden without the script, which stores the choice
/// in this browser.
fn theme_button() -> String {
    format!(
        r#"<button type="button" id="theme" hidden data-mode="auto" data-text-auto="{auto}" data-text-light="{light}" data-text-dark="{dark}"><svg class="i-auto" viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="8"/><path class="fill" d="M12 4a8 8 0 0 1 0 16z"/></svg><svg class="i-light" viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="4"/><path d="M12 2.5v2M12 19.5v2M2.5 12h2M19.5 12h2M5.3 5.3l1.4 1.4M17.3 17.3l1.4 1.4M5.3 18.7l1.4-1.4M17.3 6.7l1.4-1.4"/></svg><svg class="i-dark" viewBox="0 0 24 24" aria-hidden="true"><path d="M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z"/></svg></button>"#,
        auto = esc(text::THEME_AUTO),
        light = esc(text::THEME_LIGHT),
        dark = esc(text::THEME_DARK),
    )
}

fn top_bar(status: &Status, nav: Nav) -> String {
    let me = match (&status.name, &status.device_label) {
        (Some(n), Some(l)) if !l.is_empty() => {
            format!(r#"<span class="me-name">{}</span><span class="me-device">{}</span>"#, esc(n), esc(l))
        }
        (Some(n), _) => format!(r#"<span class="me-name">{}</span>"#, esc(n)),
        _ => String::new(),
    };
    let (dot_class, dot_text) =
        if status.online { ("dot online", text::ONLINE) } else { ("dot offline", text::OFFLINE) };
    let link = |target: Nav, href: &str, label: &str, badge: Option<(u64, &str, &str)>| {
        let current = if nav == target { r#" aria-current="page""# } else { "" };
        let badge = badge
            .map(|(n, id, what)| {
                let hidden = if n == 0 { " hidden" } else { "" };
                format!(r#" <span class="badge" id="{id}" aria-label="{n} {}"{hidden}>{n}</span>"#, esc(what))
            })
            .unwrap_or_default();
        format!(r#"<a href="{href}"{current}>{}{badge}</a>"#, esc(label))
    };
    format!(
        r#"<header id="topbar">
<div class="who"><a class="brand" href="/" data-knocks="{knocks}">{knocker}{brand}</a> <span class="me">{me}</span> <span class="{dot_class}" id="dot" tabindex="0" role="img" aria-label="{dot_text}" data-online="{online}" data-text-online="{t_on}" data-text-offline="{t_off}"><span class="tip">{dot_text}</span></span></div>
<div class="bar-end"><nav>{home} {contacts} {agents} {tasks} {activity}</nav> {theme}</div>
</header>"#,
        theme = theme_button(),
        brand = esc(text::BRAND),
        knocker = KNOCKER,
        knocks = status.pending_knocks,
        dot_text = esc(dot_text),
        online = status.online,
        t_on = esc(text::ONLINE),
        t_off = esc(text::OFFLINE),
        home = link(Nav::Home, "/", text::NAV_HOME, Some((status.waiting(), "badge-home", text::WAITING_ITEMS))),
        contacts = link(
            Nav::Contacts,
            "/contacts",
            text::NAV_CONTACTS,
            Some((status.pending_knocks, "badge-contacts", text::PEOPLE_KNOCKING))
        ),
        agents = link(Nav::Agents, "/agents", text::NAV_AGENTS, None),
        tasks = link(Nav::Tasks, "/tasks", text::NAV_TASKS, None),
        activity = link(
            Nav::Activity,
            "/activity",
            text::NAV_ACTIVITY,
            Some((status.unread, "badge-activity", text::UNREAD_MESSAGES))
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_everything_dangerous() {
        assert_eq!(
            esc(r#"<script>alert("x")</script> & 'y'"#),
            "&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt; &amp; &#39;y&#39;"
        );
    }

    #[test]
    fn abbreviates_links_and_lines() {
        let id = "3f9a2c1e".repeat(8);
        assert_eq!(
            abbreviate(&format!("http://klopf.localhost:7557/i#{id}.abcdefghijklmnopqrstuvk7qm")),
            "http://klopf.localhost:7557/i#3f9a...k7qm"
        );
        assert_eq!(abbreviate(&format!("klopf:{id}")), "klopf:3f9a...2c1e");
        assert_eq!(abbreviate("short"), "short");
    }
}
