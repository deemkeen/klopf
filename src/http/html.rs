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

/// Escapes text like [`esc`], and makes each web address in it (http or https) a link that opens
/// in a new tab. Only the page changes, not the text: the link shows the whole address, so the
/// person sees where it goes.
pub fn linked(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some((start, len)) = next_address(rest) {
        let address = &rest[start..start + len];
        out.push_str(&esc(&rest[..start]));
        out.push_str(&format!(
            r#"<a class="in-text" href="{0}" target="_blank" rel="noopener noreferrer nofollow">{0}</a>"#,
            esc(address)
        ));
        rest = &rest[start + len..];
    }
    out.push_str(&esc(rest));
    out
}

/// Where the first web address in `s` starts, and how long it is.
fn next_address(s: &str) -> Option<(usize, usize)> {
    // ASCII lowercase keeps every byte where it is.
    let lower = s.to_ascii_lowercase();
    let mut from = 0;
    loop {
        let start = from + ["https://", "http://"].iter().filter_map(|p| lower[from..].find(p)).min()?;
        // "xhttp://" is no address of its own.
        let joined = s[..start].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '/');
        let scheme = if lower[start..].starts_with("https://") { 8 } else { 7 };
        let len = address_len(&s[start..]);
        if !joined && len > scheme {
            return Some((start, len));
        }
        from = start + scheme;
    }
}

/// The length of the address at the start of `s`: up to a space or a quote, without the
/// punctuation that ends a sentence or a bracket it is in.
fn address_len(s: &str) -> usize {
    let mut end = s
        .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`' | '“' | '”' | '„' | '«' | '»'))
        .unwrap_or(s.len());
    loop {
        let Some(last) = s[..end].chars().next_back() else { return end };
        let open = |o: char| s[..end].matches(o).count();
        let unbalanced = match last {
            ')' => open('(') < open(')'),
            ']' => open('[') < open(']'),
            '}' => open('{') < open('}'),
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '_' => true,
            _ => false,
        };
        if !unbalanced {
            return end;
        }
        end -= last.len_utf8();
    }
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
        r#"<div class="copyline"><code title="{label}">{shown}</code> <button type="button" class="small secondary" data-copy="{full}" data-copied="{copied}" aria-label="{copy}: {label}">{copy}</button></div>{by_hand}"#,
        label = esc(label),
        shown = esc(&abbreviate(value)),
        full = esc(value),
        copy = esc(text::COPY),
        copied = esc(text::COPIED),
        by_hand = by_hand(label, value),
    )
}

/// Without the script, Copy cannot work: a closed field shows the whole value to select and
/// copy by hand. With the script it is hidden, and the value is never shown in full.
pub fn by_hand(label: &str, value: &str) -> String {
    format!(
        r#"<details class="by-hand"><summary>{summary}</summary><textarea class="field" readonly rows="3" aria-label="{label}">{value}</textarea></details>"#,
        summary = esc(text::COPY_BY_HAND),
        label = esc(label),
        value = esc(value),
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

/// A contact's round avatar: initials, and the picture over them if the contact sent one.
pub fn avatar_of(c: &crate::store::Contact, extra: &str) -> String {
    let class = if extra.is_empty() { "avatar".to_owned() } else { format!("avatar {extra}") };
    format!(
        r#"<span class="{class}" aria-hidden="true">{}{}</span>"#,
        esc(&initials(&c.display_name())),
        super::side::picture(c)
    )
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

/// Where a page sits. A page of the portal (a conversation, a sheet, a guided flow) has
/// `None`; the pages under Advanced name their tab.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    None,
    Computer,
    Contacts,
    Agents,
    Apps,
    Tasks,
    Activity,
}

impl Nav {
    /// Whether the page is one of those under Advanced.
    pub fn advanced(self) -> bool {
        self != Nav::None
    }
}

pub struct Page {
    pub nav: Nav,
    /// Shown in `<main data-page>`; the script uses it.
    pub kind: &'static str,
    /// The address this content belongs to. The script puts it in the address bar after a form.
    pub url: String,
    /// Set when the script reloads the content on a change: the state (`Shared::rev`) the
    /// content was read at, taken before reading it. The script compares with it, so a change
    /// right after, like a small file that arrives at once, is not missed.
    pub live: Option<u64>,
    /// Whether to show the side list. Not on the first start.
    pub side: bool,
    pub body: String,
}

/// This Klopf's version, and its commit if the build was given one, as `klopf version` says it.
pub fn version_line() -> String {
    match option_env!("KLOPF_COMMIT").filter(|c| !c.is_empty()) {
        Some(commit) => format!("{} ({})", crate::VERSION, &commit[..commit.len().min(12)]),
        None => crate::VERSION.to_owned(),
    }
}

/// A page of the portal. `side` is the side list; without it, as on the first start, the
/// page is one column.
pub fn layout(status: &Status, token: &str, page: &Page, side: Option<&str>) -> String {
    let badges = status.pending_knocks + status.unread + status.waiting();
    let title = text::tab_title(status.name.as_deref(), status.device_label.as_deref());
    let title = if badges > 0 { format!("({badges}) {title}") } else { title };
    // On a phone the side list is the page `/people`; this leads there from every other page.
    let up = if side.is_some() && page.kind != "people" {
        let n = status.pending_knocks + status.waiting();
        let badge = if n > 0 {
            format!(r#" <span class="badge" aria-label="{}">{n}</span>"#, esc(&text::side_badge(n)))
        } else {
            String::new()
        };
        format!(r#"<p class="to-people"><a href="/people">{}{badge}</a></p>"#, esc(text::ALL_CONTACTS))
    } else {
        String::new()
    };
    let tabs = if page.nav.advanced() { advanced_tabs(status, page.nav) } else { String::new() };
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="klopf-token" content="{token}">
<title>{title}</title>
<link rel="icon" href="/static/icon.png" type="image/png" sizes="64x64">
<link rel="icon" href="/static/icon.svg" type="image/svg+xml" sizes="any">
<link rel="preload" href="/static/fonts/BricolageGrotesque.ttf" as="font" type="font/ttf" crossorigin>
<link rel="stylesheet" href="/static/app.css">
<script src="/static/theme.js"></script>
<script src="/static/app.js" defer></script>
</head>
<body>
<div class="app{single}{people}">
{side}<div class="main">
<main id="main" data-page="{kind}" data-url="{url}"{live}>
{up}{tabs}{body}
</main>
<footer class="version">{version}</footer>
</div>
</div>
</body>
</html>
"#,
        token = esc(token),
        version = esc(&text::running_version(&version_line())),
        title = esc(&title),
        kind = esc(page.kind),
        url = esc(&page.url),
        live = page.live.map(|rev| format!(r#" data-live data-rev="{rev}""#)).unwrap_or_default(),
        body = page.body,
        single = if side.is_some() { "" } else { " app--single" },
        people = if page.kind == "people" { " app--people" } else { "" },
        side = side
            .map(|s| format!(r#"<nav class="side" id="side" aria-label="{}">{s}</nav>"#, esc(text::SIDE_HEADING)))
            .unwrap_or_default(),
    )
}

/// The colors switch: Auto, Light, Dark. Hidden without the script, which stores the choice
/// in this browser.
pub fn theme_button() -> String {
    format!(
        r#"<button type="button" id="theme" hidden data-mode="auto" data-text-auto="{auto}" data-text-light="{light}" data-text-dark="{dark}"><svg class="i-auto" viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="8"/><path class="fill" d="M12 4a8 8 0 0 1 0 16z"/></svg><svg class="i-light" viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="4"/><path d="M12 2.5v2M12 19.5v2M2.5 12h2M19.5 12h2M5.3 5.3l1.4 1.4M17.3 17.3l1.4 1.4M5.3 18.7l1.4-1.4M17.3 6.7l1.4-1.4"/></svg><svg class="i-dark" viewBox="0 0 24 24" aria-hidden="true"><path d="M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z"/></svg></button>"#,
        auto = esc(text::THEME_AUTO),
        light = esc(text::THEME_LIGHT),
        dark = esc(text::THEME_DARK),
    )
}

/// The tabs at the top of every page under Advanced.
fn advanced_tabs(status: &Status, nav: Nav) -> String {
    let tab = |target: Nav, href: &str, label: &str, badge: Option<(u64, String)>| {
        let current = if nav == target { r#" aria-current="page""# } else { "" };
        let badge = badge
            .map(|(n, what)| {
                let hidden = if n == 0 { " hidden" } else { "" };
                format!(r#" <span class="badge" id="badge-activity" aria-label="{}"{hidden}>{n}</span>"#, esc(&what))
            })
            .unwrap_or_default();
        format!(r#"<a href="{href}"{current}>{}{badge}</a>"#, esc(label))
    };
    format!(
        r#"<div class="advanced-head"><p class="advanced-title">{title}</p><nav class="tabs" aria-label="{title}">{computer}{contacts}{agents}{apps}{tasks}{activity}</nav></div>"#,
        title = esc(text::ADVANCED),
        computer = tab(Nav::Computer, "/advanced", text::NAV_COMPUTER, None),
        contacts = tab(Nav::Contacts, "/contacts", text::NAV_CONTACTS, None),
        agents = tab(Nav::Agents, "/agents", text::NAV_AGENTS, None),
        apps = tab(Nav::Apps, "/apps", text::NAV_APPS, None),
        tasks = tab(Nav::Tasks, "/tasks", text::NAV_TASKS, None),
        activity = tab(
            Nav::Activity,
            "/activity",
            text::NAV_ACTIVITY,
            Some((status.unread, text::unread_messages(status.unread)))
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

    /// The addresses `linked` made links of, in order.
    fn links(s: &str) -> Vec<String> {
        let out = linked(s);
        out.split(r#"<a class="in-text" href=""#).skip(1).map(|p| p[..p.find('"').unwrap()].to_owned()).collect()
    }

    #[test]
    fn links_web_addresses_and_keeps_the_text() {
        let a = r#"<a class="in-text" href="https://example.org/a?b=1&amp;c=2" target="_blank" rel="noopener noreferrer nofollow">https://example.org/a?b=1&amp;c=2</a>"#;
        assert_eq!(linked("See https://example.org/a?b=1&c=2."), format!("See {a}."));
        // Without an address, as esc.
        assert_eq!(linked("<b> & 'x'"), esc("<b> & 'x'"));
        assert_eq!(
            links("(see http://x.de/wiki/A_(b)), and https://y.com/, ok?"),
            ["http://x.de/wiki/A_(b)", "https://y.com/"]
        );
        assert_eq!(links("[https://x.de/p]"), ["https://x.de/p"]);
        assert_eq!(links("**https://x.de**"), ["https://x.de"]);
        assert_eq!(links("„https://x.de/ä?q=ü“ weiter"), ["https://x.de/ä?q=ü"]);
        assert_eq!(links("HTTPS://X.DE\nhttp://y.de"), ["HTTPS://X.DE", "http://y.de"]);
        // No address: a bare scheme, one in a word, another scheme.
        assert!(links("https:// and xhttps://x.de and javascript:alert(1) and ftp://x.de").is_empty());
        // A quote ends it, so nothing gets out of the attribute.
        assert_eq!(links(r#"https://x.de/"onmouseover="a"#), ["https://x.de/"]);
        assert!(!linked(r#"https://x.de/'onmouseover='a"#).contains("'on"));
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
