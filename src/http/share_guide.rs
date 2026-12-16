//! Sharing a folder, guided (SPEC-UI 08): three questions in the contact's conversation, then
//! a summary with "Share" and "Start over".
//!
//! Nothing is stored before "Share". Every answer so far travels in hidden fields of the next
//! form, so the flow works without the script, and leaving it halfway leaves nothing behind.
//! Sharing without an end date and hiding files stay on the full share form.

use std::{
    collections::HashMap,
    fs,
    path::{Path as FsPath, PathBuf},
    sync::Arc,
};

use chrono::{Local, NaiveDate};

use super::{
    conversation::{self, klopf_bubble, you_bubble},
    html::{Nav, Page, esc, form},
    text,
};
use crate::{
    daemon::{
        Shared,
        grants::{self, CreateGrant, Protected, Until},
        settings::home_dir,
    },
    proto::grant::ALL_AGENTS,
    store::{Contact, Exception, ExceptionMode, MAX_EXCEPTIONS, PERSON, valid_agent_name},
};

/// The most files the list "Tick what needs your OK" shows; the rest is typed.
const MAX_LISTED: usize = 200;
/// How deep the list goes into sub-folders.
const MAX_DEPTH: usize = 4;
/// Counting stops here: "more than 10,000 files".
const MAX_COUNTED: usize = 10_000;

/// The answers so far. `until` is "30", "90" or "date"; `asks` is `None` until question 3 is
/// answered.
#[derive(Debug, Default, Clone)]
pub(super) struct Guide {
    folder: String,
    browse: Option<String>,
    until: String,
    date: String,
    picking: bool,
    asks: Option<Vec<String>>,
    /// From an incoming ask: the own agent asked, and the contact's agent that asked.
    agent: String,
    to: String,
    /// Klopf's sentence when an answer did not fit.
    error: Option<String>,
    /// Started from the folders window, which "Share" opens again.
    pub(super) back_to_folders: bool,
}

impl Guide {
    pub(super) fn fresh(agent: Option<String>, to: Option<String>) -> Guide {
        Guide {
            agent: agent.unwrap_or_default(),
            to: to.filter(|t| valid_agent_name(t)).unwrap_or_default(),
            ..Default::default()
        }
    }

    fn parse(f: &HashMap<String, String>) -> Guide {
        let get = |k: &str| f.get(k).map(|v| v.trim().to_owned()).unwrap_or_default();
        let asks = (get("asked") == "1").then(|| {
            (0..=MAX_EXCEPTIONS).map_while(|i| f.get(&format!("a_{i}")).cloned()).filter(|p| !p.is_empty()).collect()
        });
        Guide {
            folder: get("folder"),
            browse: Some(get("browse")).filter(|b| !b.is_empty()),
            until: get("until"),
            date: get("date"),
            picking: get("picking") == "1",
            asks,
            agent: get("agent"),
            to: Some(get("to")).filter(|t| valid_agent_name(t)).unwrap_or_default(),
            error: None,
            back_to_folders: get("back") == "folders",
        }
    }

    /// The hidden fields that carry the answers to the next form.
    fn hidden(&self) -> String {
        let mut out = String::from(r#"<input type="hidden" name="guide" value="1">"#);
        let mut put = |k: &str, v: &str| {
            if !v.is_empty() {
                out.push_str(&format!(r#"<input type="hidden" name="{}" value="{}">"#, esc(k), esc(v)));
            }
        };
        put("folder", &self.folder);
        put("until", &self.until);
        if self.last_day().is_some() {
            put("date", &self.date);
        }
        put("agent", &self.agent);
        put("to", &self.to);
        if self.back_to_folders {
            put("back", "folders");
        }
        if let Some(asks) = &self.asks {
            put("asked", "1");
            for (i, a) in asks.iter().enumerate() {
                put(&format!("a_{i}"), a);
            }
        }
        out
    }

    /// The last day, once question 2 is answered.
    fn last_day(&self) -> Option<NaiveDate> {
        let today = Local::now().date_naive();
        match self.until.as_str() {
            "30" => today.checked_add_days(chrono::Days::new(30)),
            "90" => today.checked_add_days(chrono::Days::new(90)),
            "date" => NaiveDate::parse_from_str(&self.date, "%Y-%m-%d").ok().filter(|d| *d >= today),
            _ => None,
        }
    }

    fn until(&self) -> Option<Until> {
        match self.until.as_str() {
            "30" => Some(Until::Days(30)),
            "90" => Some(Until::Days(90)),
            "date" => self.last_day().map(Until::Date),
            _ => None,
        }
    }

    fn root(&self) -> Option<PathBuf> {
        fs::canonicalize(&self.folder).ok()
    }
}

/// One step of the flow: `op` is the button pressed. `Some` is the conversation to show
/// after "Share".
pub(super) fn step(
    shared: &Arc<Shared>,
    c: &Contact,
    f: &HashMap<String, String>,
) -> anyhow::Result<Result<Page, (String, String)>> {
    let mut g = Guide::parse(f);
    let op = f.get("op").map(String::as_str).unwrap_or("");
    let (verb, arg) = op.split_once(':').unwrap_or((op, ""));
    match verb {
        "choose" => g.browse = Some(g.folder.clone()).filter(|p| FsPath::new(p).is_dir()).or_else(home_text),
        "open" => g.browse = Some(arg.to_owned()),
        "use" => {
            if let Some(b) = g.browse.take() {
                match grants::check_folder(FsPath::new(&b), &Protected::of(shared)) {
                    Ok(_) => g.folder = b,
                    Err(e) => {
                        g.error = Some(grants::forbidden_sentence(e).into());
                        g.browse = Some(b);
                    }
                }
            }
        }
        "until" => {
            g.until = arg.to_owned();
            g.date.clear();
        }
        "date" => {
            g.until = "date".into();
            if g.last_day().is_none() {
                g.error = Some(
                    if NaiveDate::parse_from_str(&g.date, "%Y-%m-%d").is_ok() {
                        grants::GrantError::DatePassed
                    } else {
                        grants::GrantError::BadDate
                    }
                    .to_string(),
                );
            }
        }
        "agent" if arg == PERSON || shared.store.agent(arg)?.is_some() => g.agent = arg.to_owned(),
        "asks" if arg == "none" => g.asks = Some(vec![]),
        "asks" => g.picking = true,
        "picked" => {
            let mut asks: Vec<String> = (0..MAX_LISTED).filter_map(|i| f.get(&format!("tick_{i}")).cloned()).collect();
            if let Some(typed) = f.get("typed").map(|t| t.trim().trim_matches('/').to_owned()).filter(|t| !t.is_empty())
            {
                asks.push(typed);
            }
            asks.dedup();
            g.asks = Some(asks);
        }
        "share" => return share(shared, c, &g),
        _ => {}
    }
    Ok(Ok(page(shared, c, &g)?))
}

fn home_text() -> Option<String> {
    home_dir().and_then(|h| h.to_str().map(str::to_owned))
}

/// "Share": creates the share. `Err` carries the conversation's last two bubbles.
fn share(shared: &Arc<Shared>, c: &Contact, g: &Guide) -> anyhow::Result<Result<Page, (String, String)>> {
    let (Some(until), Some(asks)) = (g.until(), g.asks.clone()) else {
        return Ok(Ok(page(shared, c, g)?));
    };
    let Some(sharer) = sharer(shared, g)? else {
        return Ok(Ok(page(shared, c, g)?));
    };
    let label = super::share::label_from(&folder_name(&g.folder));
    let created = grants::create(
        shared,
        CreateGrant {
            agent: Some(sharer),
            contact: c.device_id.clone(),
            to_agent: if g.to.is_empty() { ALL_AGENTS.into() } else { g.to.clone() },
            label,
            folder: g.folder.clone(),
            exceptions: asks.into_iter().map(|path| Exception { path, mode: ExceptionMode::Ask }).collect(),
            until,
            ask_in_return: false,
        },
    )?;
    match created {
        Ok(_) => Ok(Err((text::SHARE.to_owned(), text::shared_folder(&c.display_name())))),
        Err(e) => {
            let mut g = g.clone();
            g.error = Some(e.to_string());
            Ok(Ok(page(shared, c, &g)?))
        }
    }
}

/// Who shares: the person or the agent chosen, or the one an incoming ask named. Without own
/// agents, always the person. `None` while the person still has to choose.
fn sharer(shared: &Shared, g: &Guide) -> anyhow::Result<Option<String>> {
    let agents = shared.store.agents_without_apps()?;
    Ok(if g.agent == PERSON || agents.iter().any(|a| a.name == g.agent) {
        Some(g.agent.clone())
    } else if agents.is_empty() {
        Some(PERSON.to_owned())
    } else {
        None
    })
}

fn folder_name(path: &str) -> String {
    FsPath::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// "Documents / Receipts 2026" for a folder inside the home folder, else the whole path.
fn shown_path(path: &str) -> String {
    let p = FsPath::new(path);
    match home_dir().and_then(|h| p.strip_prefix(h).ok().map(FsPath::to_path_buf)) {
        Some(rel) if rel.components().next().is_some() => {
            rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join(" / ")
        }
        _ => path.to_owned(),
    }
}

/// The files in `root`, as paths relative to it, depth first and sorted; dot files left out.
fn files_in(root: &FsPath, limit: usize) -> Vec<String> {
    fn walk(root: &FsPath, dir: &FsPath, depth: usize, limit: usize, out: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        let mut entries: Vec<_> =
            entries.flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            if out.len() >= limit {
                return;
            }
            let Ok(t) = e.file_type() else { continue };
            if t.is_file() {
                if let Ok(rel) = e.path().strip_prefix(root) {
                    let parts: Vec<String> =
                        rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
                    out.push(parts.join("/"));
                }
            } else if t.is_dir() && depth < MAX_DEPTH {
                walk(root, &e.path(), depth + 1, limit, out);
            }
        }
    }
    let mut out = vec![];
    walk(root, root, 0, limit, &mut out);
    out
}

fn klopf_says(heading: &str, line: &str) -> String {
    let line = if line.is_empty() { String::new() } else { format!(r#"<p class="quiet">{}</p>"#, esc(line)) };
    klopf_bubble(&format!("<h3>{}</h3>{line}", esc(heading)), "")
}

/// A row of reply buttons that each post the answers so far and one `op`.
fn replies(action: &str, token: &str, g: &Guide, buttons: &[(&str, &str, bool)]) -> String {
    let inner: String = buttons
        .iter()
        .map(|(op, label, primary)| {
            format!(
                r#"<button class="pill{}" name="op" value="{}">{}</button>"#,
                if *primary { " pill--primary" } else { "" },
                esc(op),
                esc(label)
            )
        })
        .collect();
    form(action, token, &format!(r#"{}<div class="replies">{inner}</div>"#, g.hidden()))
}

/// The folder chooser inside Klopf's bubble: where it is, Up, the sub-folders, "Use this folder".
fn chooser(shared: &Shared, action: &str, token: &str, g: &Guide, browse: &str) -> String {
    let Some(l) = grants::list_folder(Some(browse), false) else {
        return klopf_bubble(&format!("<p>{}</p>", esc(text::FOLDER_NOT_FOUND)), "");
    };
    let why = grants::refusal(FsPath::new(&l.path), &Protected::of(shared));
    let up = l
        .parent
        .as_ref()
        .map(|p| format!(r#"<button class="pill" name="op" value="open:{}">{}</button>"#, esc(p), esc(text::UP)))
        .unwrap_or_default();
    let join = |n: &str| FsPath::new(&l.path).join(n).to_string_lossy().into_owned();
    let items: String = l
        .folders
        .iter()
        .map(|n| {
            format!(
                r#"<li><button class="linklike" name="op" value="open:{}">{}/</button></li>"#,
                esc(&join(n)),
                esc(n)
            )
        })
        .collect();
    let list = if items.is_empty() {
        format!(r#"<p class="quiet">{}</p>"#, esc(text::EMPTY_FOLDER))
    } else {
        format!(r#"<ul class="picker-list">{items}</ul>"#)
    };
    let inner = format!(
        r#"{hidden}<input type="hidden" name="browse" value="{path}"><p class="picker-path"><code>{path}</code></p>{list}{why_not}<div class="replies replies--left">{up}{use_it}</div>"#,
        hidden = g.hidden(),
        path = esc(&l.path),
        // An old page may still send "use", and is told the same.
        why_not = why
            .filter(|_| g.error.is_none())
            .map(|w| format!(r#"<p class="quiet">{}</p>"#, esc(w)))
            .unwrap_or_default(),
        use_it = match why {
            Some(_) => String::new(),
            None => format!(
                r#"<button class="pill pill--primary" name="op" value="use">{}</button>"#,
                esc(text::USE_THIS_FOLDER)
            ),
        },
    );
    klopf_bubble(&form(action, token, &inner), " bubble--wide")
}

/// The folder as the person's answer: its name, how many files, where.
fn folder_card(path: &str) -> String {
    let mut count = 0usize;
    let mut stack = vec![PathBuf::from(path)];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(e.path()),
                Ok(t) if t.is_file() => count += 1,
                _ => {}
            }
            if count >= MAX_COUNTED {
                break;
            }
        }
        if count >= MAX_COUNTED {
            break;
        }
    }
    format!(
        r#"<div class="bubble bubble--you folder-card"><span class="folder-card__name">{name}</span><span class="folder-card__where">{files} · {where_}</span></div>"#,
        name = esc(&folder_name(path)),
        files = esc(&text::files_in_folder(count)),
        where_ = esc(&shown_path(path)),
    )
}

fn day_words(d: NaiveDate) -> String {
    d.format("%-d %B %Y").to_string()
}

/// The page: the contact's head, then the questions answered so far and the open one.
pub(super) fn page(shared: &Shared, c: &Contact, g: &Guide) -> anyhow::Result<Page> {
    let token = shared.token();
    let name = c.display_name();
    let action = format!("/contacts/{}/share", c.device_id);
    let mut s = String::new();

    let error = |s: &mut String| {
        if let Some(e) = &g.error {
            s.push_str(&klopf_bubble(&format!("<p>{}</p>", esc(e)), " bubble--warn"));
        }
    };

    // With "only checked contacts", sharing waits for the PIN check, as `grants::create` does.
    if !c.verified && shared.store.flag(crate::store::keys::VERIFIED_ONLY)? {
        s.push_str(&klopf_bubble(
            &format!(
                r#"<p>{}</p><div class="replies replies--left"><a class="pill pill--primary" href="/contacts/{}/sheet#verify">{}</a></div>"#,
                esc(&grants::GrantError::NotVerified(name.clone()).to_string()),
                esc(&c.device_id),
                esc(text::CHECK_WITH_PIN),
            ),
            "",
        ));
        return Ok(frame(shared, c, &s));
    }

    // 1. The folder.
    s.push_str(&klopf_says(&text::which_folder(&name), &text::which_folder_why(&name)));
    if g.folder.is_empty() {
        match &g.browse {
            Some(b) => {
                error(&mut s);
                s.push_str(&chooser(shared, &action, token, g, b));
            }
            None => s.push_str(&replies(&action, token, g, &[("choose", text::CHOOSE_A_FOLDER, true)])),
        }
        return Ok(frame(shared, c, &s));
    }
    s.push_str(&folder_card(&g.folder));

    // 2. How long.
    s.push_str(&klopf_says(text::FOR_HOW_LONG, ""));
    let Some(last) = g.last_day() else {
        error(&mut s);
        if g.until == "date" {
            let inner = format!(
                r#"{hidden}<label class="field-label" for="date">{label}</label><input class="field" type="date" id="date" name="date" value="{date}" min="{min}" required><button class="pill pill--primary" name="op" value="date">{done}</button>"#,
                hidden = g.hidden(),
                label = esc(text::THE_LAST_DAY),
                date = esc(&g.date),
                min = Local::now().date_naive().format("%Y-%m-%d"),
                done = esc(text::CONTINUE),
            );
            s.push_str(&you_bubble(text::UNTIL_A_DATE));
            s.push_str(&form(&action, token, &format!(r#"<div class="answer">{inner}</div>"#)));
        } else {
            s.push_str(&replies(
                &action,
                token,
                g,
                &[
                    ("until:30", text::DAYS_30, true),
                    ("until:90", text::DAYS_90, false),
                    ("until:date", text::UNTIL_A_DATE, false),
                ],
            ));
        }
        return Ok(frame(shared, c, &s));
    };
    s.push_str(&you_bubble(
        match g.until.as_str() {
            "30" => text::DAYS_30.to_owned(),
            "90" => text::DAYS_90.to_owned(),
            _ => text::until_day(&day_words(last)),
        }
        .as_str(),
    ));

    // 3. What asks first.
    s.push_str(&klopf_bubble(
        &format!(
            "<p>{}</p><h3>{}</h3>",
            esc(&text::until_day_reminds(&day_words(last))),
            esc(&text::ask_before_reading(&name))
        ),
        "",
    ));
    let Some(asks) = &g.asks else {
        if g.picking {
            s.push_str(&you_bubble(text::YES_I_PICK_FILES));
            s.push_str(&picker(&action, token, g));
        } else {
            s.push_str(&replies(
                &action,
                token,
                g,
                &[("asks:none", text::NO_ALL_OF_IT, true), ("asks:pick", text::YES_I_PICK_FILES, false)],
            ));
        }
        return Ok(frame(shared, c, &s));
    };
    if asks.is_empty() {
        s.push_str(&you_bubble(text::NO_ALL_OF_IT));
    } else {
        s.push_str(&you_bubble(text::YES_I_PICK_FILES));
        s.push_str(&you_bubble(&text::files_ask_first(asks.len())));
    }

    // 4. Who shares, when the person has agents too.
    let Some(sharer) = sharer(shared, g)? else {
        s.push_str(&klopf_says(&text::who_shares(&name), text::WHO_SHARES_WHY));
        let mut choices = vec![(format!("agent:{PERSON}"), text::SHARER_YOU.to_owned(), true)];
        for a in shared.store.agents_without_apps()? {
            choices.push((format!("agent:{}", a.name), a.name.clone(), false));
        }
        let refs: Vec<(&str, &str, bool)> = choices.iter().map(|(o, l, p)| (o.as_str(), l.as_str(), *p)).collect();
        s.push_str(&replies(&action, token, g, &refs));
        return Ok(frame(shared, c, &s));
    };
    if !shared.store.agents_without_apps()?.is_empty() {
        s.push_str(&you_bubble(if sharer == PERSON { text::SHARER_YOU } else { &sharer }));
    }

    // The summary.
    let asks_html = if asks.is_empty() {
        esc(text::SUMMARY_NOTHING)
    } else {
        asks.iter().map(|a| format!("<bdi>{}</bdi>", esc(&a.replace('/', " / ")))).collect::<Vec<_>>().join("<br>")
    };
    let row = |k: &str, v: &str| format!("<div><dt>{}</dt><dd>{v}</dd></div>", esc(k));
    // Through which agent, when an agent shares; and that sharing shows a hidden one.
    let agent = shared.store.agent(&sharer)?;
    let through = match &agent {
        Some(a) => row(text::SUMMARY_THROUGH, &format!("<bdi>{}</bdi>", esc(&a.name))),
        None => String::new(),
    };
    let hidden = agent
        .filter(|a| !a.visible_to_contact(&c.device_id))
        .map(|a| format!(r#"<p class="quiet">{}</p>"#, esc(&text::agent_hidden_from(&a.name, &name))))
        .unwrap_or_default();
    let summary = format!(
        r#"<h3>{title}</h3><dl class="share-summary">{folder}{with}{until}{asks}{label}{through}</dl>{hidden}<p class="quiet">{receipt}</p>"#,
        title = esc(text::READY_TO_SHARE),
        folder = row(text::SUMMARY_FOLDER, &format!("<bdi>{}</bdi>", esc(&folder_name(&g.folder)))),
        with = row(text::SUMMARY_WITH, &format!("<bdi>{}</bdi>", esc(&name))),
        until = row(text::SUMMARY_UNTIL, &esc(&day_words(last))),
        asks = row(text::SUMMARY_ASKS_FIRST, &asks_html),
        label = row(text::SUMMARY_THEY_SEE, &esc(&super::share::label_from(&folder_name(&g.folder)))),
        receipt = esc(text::EVERY_READ_RECEIPT),
    );
    s.push_str(&klopf_bubble(&summary, ""));
    error(&mut s);
    let start_over = format!(r#"<a class="pill" href="{}">{}</a>"#, esc(&action), esc(text::START_OVER));
    s.push_str(&form(
        &action,
        token,
        &format!(
            r#"{}<div class="replies"><button class="pill pill--primary" name="op" value="share">{}</button>{start_over}</div>"#,
            g.hidden(),
            esc(text::SHARE)
        ),
    ));
    Ok(frame(shared, c, &s))
}

/// "Tick what needs your OK each time": the files of the folder, and a field for a path.
fn picker(action: &str, token: &str, g: &Guide) -> String {
    let files = g.root().map(|r| files_in(&r, MAX_LISTED + 1)).unwrap_or_default();
    let more = files.len() > MAX_LISTED;
    let ticks: String = files
        .iter()
        .take(MAX_LISTED)
        .enumerate()
        .map(|(i, p)| {
            format!(
                r#"<li><label class="tick"><input type="checkbox" name="tick_{i}" value="{v}"> <bdi class="path">{shown}</bdi></label></li>"#,
                v = esc(p),
                shown = esc(&p.replace('/', " / ")),
            )
        })
        .collect();
    let note = if files.is_empty() {
        format!(r#"<p class="quiet">{}</p>"#, esc(text::NO_FILES_TO_TICK))
    } else if more {
        format!(r#"<p class="quiet">{}</p>"#, esc(&text::more_files_than_shown(MAX_LISTED)))
    } else {
        String::new()
    };
    let list = if ticks.is_empty() { String::new() } else { format!(r#"<ul class="ticks">{ticks}</ul>"#) };
    let inner = format!(
        r#"{hidden}<input type="hidden" name="picking" value="1"><h3>{title}</h3>{list}{note}<label for="typed">{typed}</label><input class="field" id="typed" name="typed" autocomplete="off" spellcheck="false"><div class="replies replies--left"><button class="pill pill--primary" name="op" value="picked">{done}</button></div>"#,
        hidden = g.hidden(),
        title = esc(text::TICK_WHAT_ASKS),
        typed = esc(text::TYPE_A_PATH),
        done = esc(text::DONE),
    );
    klopf_bubble(&form(action, token, &inner), " bubble--wide")
}

/// The contact's conversation head and the flow below it.
fn frame(shared: &Shared, c: &Contact, stream: &str) -> Page {
    let back = format!("/contacts/{}", c.device_id);
    let head = conversation::head(shared, c, &back).unwrap_or_default();
    Page {
        nav: Nav::None,
        kind: "share-guide",
        url: format!("/contacts/{}/share", c.device_id),
        // A step of the flow is not pulled from under the person.
        live: None,
        side: true,
        body: format!(
            r#"{head}<div class="stream" id="share-guide">{stream}<p class="foot-note"><a href="/contacts/{id}/share?advanced=1">{more}</a></p></div>"#,
            id = esc(&c.device_id),
            more = esc(text::MORE_CHOICES),
        ),
    }
}
