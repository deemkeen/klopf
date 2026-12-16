//! The cards of the agent in the making (CHAT-SPEC, way E, C6): an agent of the person's
//! own, from its name to "Use this script" and to who sees it, in "Ask Klopf".
//!
//! Every card is made from what the portal holds at that moment: the agent in the store, its
//! draft and its script in use ([`scripts`]), who sees it and who may start it. The
//! conversation keeps only the name, the words typed and words about a change
//! ([`chat::AgentMaking`]).
//!
//! Five buttons act, each one thing and each as the page that exists does it: "Add agent"
//! adds a hidden agent with no script ([`agents::add`]); "Write it with …" and "Let … change
//! it" start the person's AI program for a draft ([`scripts::write`]); "Use this script"
//! puts the draft in use if it is the text the person read ([`scripts::put_in_use`]), for the
//! contacts ticked; "Show it to …" and "Hide it from …" change who sees the agent. None of
//! them does a second thing: adding writes nothing, writing uses nothing, using shows
//! nothing. There is no button that runs a script to try it.

use std::sync::Arc;

use super::{
    chat_ui::{Kind, card, who_html},
    html::{esc, feedback},
    run_ui, text,
    ui::save_switch,
    work_ui,
};
use crate::{
    daemon::{
        Shared, agents,
        chat::{AgentAct, AgentAt, AgentMaking, Intent, Said, Step, To, UseOutcome},
        scripts::{self, Script},
        writers::{self, Program},
        writing::{self, Ended},
    },
    store::{Agent, Contact, Level},
};

fn form(token: &str, class: &str, inner: &str) -> String {
    format!(
        r#"<form method="post" action="/chat" class="{class}"><input type="hidden" name="token" value="{}">{inner}</form>"#,
        esc(token)
    )
}

fn button(value: &str, label: &str, class: &str) -> String {
    format!(r#"<button class="pill{class}" name="agent" value="{}">{}</button>"#, esc(value), esc(label))
}

/// The agent a card was about goes with every button that acts.
fn of(a: &Agent) -> String {
    format!(r#"<input type="hidden" name="of" value="{}">"#, esc(&a.name))
}

fn quiet(says: &str) -> String {
    if says.is_empty() { String::new() } else { format!(r#"<p class="quiet">{}</p>"#, esc(says)) }
}

fn note(m: &AgentMaking) -> String {
    m.note.as_ref().map(|(says, good)| feedback(says, *good)).unwrap_or_default()
}

/// The agent of the person's own with this name. Klopf's own agents are none, and neither is
/// an app from outside: it gets no script here.
pub(super) fn own(shared: &Shared, name: &str) -> anyhow::Result<Option<Agent>> {
    if name.is_empty() || shared.store.is_klopf_agent(name)? || shared.store.is_app(name)? {
        return Ok(None);
    }
    shared.store.agent(name)
}

/// Words a script was written from are used up, whatever comes next.
pub(super) fn words_used(shared: &Shared) -> anyhow::Result<()> {
    if let Some(m) = shared.chat.agent().filter(|m| !m.words.is_empty())
        && let Some(a) = current(shared)?
        && let Some(by) = scripts::draft(shared, &a)?.and_then(|s| s.by)
        && by.words == m.words
    {
        shared.chat.with_agent(|m| m.words.clear());
    }
    Ok(())
}

/// The agent in the making, where it is one.
pub(super) fn current(shared: &Shared) -> anyhow::Result<Option<Agent>> {
    match shared.chat.agent_on() {
        Some(name) => own(shared, &name),
        None => Ok(None),
    }
}

/// What the store says about the agent in the making, and whether something of it is begun.
pub(super) fn now(shared: &Shared) -> anyhow::Result<(crate::daemon::chat::AgentNow, bool)> {
    let Some(m) = shared.chat.agent() else { return Ok(Default::default()) };
    // A name typed for an agent that is not added is something typed too.
    let typed = !m.words.is_empty() || m.change.is_some() || (!m.on && !m.name.is_empty());
    let Some(a) = current(shared)? else { return Ok((Default::default(), typed)) };
    let draft = scripts::draft(shared, &a)?.is_some();
    let scripted = draft || scripts::used(shared, &a)?.is_some();
    let writes = shared.writing.now(&scripts::key(&a.name)).is_some();
    Ok((crate::daemon::chat::AgentNow { exists: true, scripted }, typed || draft || writes))
}

/// One line about what an agent does with a message now.
fn state(shared: &Shared, a: &Agent) -> anyhow::Result<String> {
    Ok(match (scripts::used(shared, a)?, scripts::draft(shared, a)?) {
        (Some(s), _) => text::script_does(&s.label),
        (None, Some(_)) => text::SCRIPT_WAITS.to_owned(),
        (None, None) => match a.on_message.level {
            Level::Command => text::chat_agent_own_command(&a.name),
            Level::Notify => text::chat_agent_notifies(&a.name),
            Level::Nothing => text::chat_agent_no_script(&a.name),
        },
    })
}

/// The field for what the agent shall do.
fn words_field(label: &str, words: &str) -> String {
    format!(
        r#"<label for="agent-words">{label}</label><textarea id="agent-words" name="words" rows="3" maxlength="{max}" placeholder="{example}">{words}</textarea>"#,
        label = esc(label),
        max = crate::daemon::chat::agent_making::MAX_WORDS,
        example = esc(text::SCRIPT_EXAMPLE),
        words = esc(words),
    )
}

/// The person's own agents, a row each: who sees it and what it does with a message. With
/// `view`, the button that shows one; it is "Ask Klopf"'s.
pub(super) fn own_rows(shared: &Shared, linked: &[Contact], view: bool) -> anyhow::Result<String> {
    let mut rows = String::new();
    for a in shared.store.agents()? {
        if shared.store.is_klopf_agent(&a.name)? {
            continue;
        }
        let app = shared.store.is_app(&a.name)?;
        // The row names the agent; read aloud, the button names it too.
        let press = if app {
            format!(
                r#"<a class="pill small" href="/apps#app-{}" aria-label="{}">{}</a>"#,
                esc(&a.name),
                esc(&text::chat_agent_view(&a.name)),
                esc(text::CHAT_VIEW)
            )
        } else {
            let press = format!(
                r#"<button class="pill small" name="agent" value="view:{}" aria-label="{}">{}</button>"#,
                esc(&a.name),
                esc(&text::chat_agent_view(&a.name)),
                esc(text::CHAT_VIEW)
            );
            if view { form(shared.token(), "", &press) } else { String::new() }
        };
        rows.push_str(&format!(
            r#"<li class="choices__row"><span class="choices__text"><span class="choices__who"><code>{name}</code></span><span class="quiet"><bdi>{sees} · {state}</bdi></span></span>{view}</li>"#,
            name = esc(&a.name),
            sees = esc(&super::ui::visibility_sentence(&a, linked)),
            state = esc(&if app { text::CHAT_AGENT_IS_APP.to_owned() } else { state(shared, &a)? }),
            view = press,
        ));
    }
    Ok(rows)
}

/// "An agent of your own", with no agent chosen: the ones that exist, each with "View", and
/// the fields for a new one. A name that is taken is shown, never overwritten.
fn describe(shared: &Shared, m: &AgentMaking, linked: &[Contact]) -> anyhow::Result<String> {
    let token = shared.token();
    let rows = own_rows(shared, linked, true)?;
    let yours = if rows.is_empty() {
        quiet(text::CHAT_NO_AGENTS)
    } else {
        format!(r#"<p>{}</p><ul class="choices">{rows}</ul>"#, esc(text::CHAT_AGENTS_YOURS))
    };
    // The name typed is one that exists: Klopf says so before any button.
    let taken = match own(shared, &m.name)? {
        Some(a) if m.note.is_none() => format!(
            r#"<p class="hint">{}</p><div class="replies replies--left">{}</div>"#,
            esc(&text::chat_agent_exists(&a.name)),
            button(&format!("view:{}", a.name), &text::chat_agent_view(&a.name), " small")
        ),
        _ => String::new(),
    };
    let fields = format!(
        r#"<h4>{title}</h4><label for="agent-name">{name_label}</label><input class="field" id="agent-name" name="name" value="{name}" maxlength="32" placeholder="books" autocomplete="off" autocapitalize="none" spellcheck="false" aria-describedby="agent-name-rule"><p class="hint rule" id="agent-name-rule">{rule}</p>{taken}{words}<p class="hint">{hint}</p>{note}<div class="replies replies--left">{add}{keep}</div>"#,
        title = esc(text::CHAT_AGENT_NEW),
        name_label = esc(text::AGENT_NAME),
        name = esc(&m.name),
        rule = esc(text::AGENT_NAME_RULE),
        words = words_field(text::CHAT_AGENT_WORDS, &m.words),
        hint = esc(text::CHAT_AGENT_WORDS_HINT),
        note = note(m),
        add = button("add", text::ADD_AGENT_BUTTON, " pill--primary"),
        keep = button("describe", text::CHAT_MAKE_KEEP, " small"),
    );
    let tool = format!(
        r#"<form method="post" action="/chat" class="shortcuts"><input type="hidden" name="token" value="{}"><button class="pill small" name="do" value="tool">{}</button><a class="pill small" href="/agents">{}</a></form>"#,
        esc(token),
        esc(text::CHAT_DO_TOOL),
        esc(text::CHAT_OPEN_AGENTS),
    );
    Ok(card(
        Kind::Asks,
        &esc(text::CHAT_AGENT_TITLE),
        &[text::CHAT_TOOL_OR_AGENT],
        &format!(
            r#"{yours}<div class="agent-new">{}{}</div>{tool}"#,
            form(token, "make", &fields),
            quiet(text::CHAT_AGENT_ADD_HINT),
        ),
    ))
}

/// What a script does, who wrote it, and its text. `open`: the text is shown, not folded.
fn script_row(s: &Script, open: bool) -> String {
    let by = match &s.by {
        Some(by) => work_ui::written_by(by, s.kind, Some(&s.program)),
        None => format!(
            r#"<div class="written-by"><p class="written-by__who">{}</p><p class="written-by__kind">{}</p></div>"#,
            esc(text::SCRIPT_WRITTEN_BY_YOU),
            esc(&text::written_kind(s.kind.sign(), s.kind.as_str()))
        ),
    };
    format!(
        r#"<ul class="lines"><li class="line">{icon}<span>{sign}{label}{by}<details class="program"{open}><summary>{lines}</summary><pre class="code">{program}</pre></details></span></li></ul>"#,
        icon = work_ui::icon(s.kind),
        sign = work_ui::sign(s.kind),
        label = esc(&s.label),
        open = if open { " open" } else { "" },
        lines = esc(&text::show_program_lines(s.program.lines().count())),
        program = esc(&s.program),
    )
}

/// "Claude Code is writing…" with "Stop".
fn writing_now(token: &str, n: &writing::Now) -> String {
    let says =
        if n.of.is_some() { text::changing_now(n.program.shown()) } else { text::writing_now(n.program.shown()) };
    format!(
        r#"<p class="writing" role="status" data-program="{}"><span class="writing__dot" aria-hidden="true"></span>{}</p><p class="hint">{}</p>{}"#,
        n.program.command(),
        esc(&says),
        esc(text::WRITING_NOW_HINT),
        form(
            token,
            "shortcuts",
            &format!(
                r##"{}<a class="pill small" href="/#last">{}</a>"##,
                button("stop", text::WRITE_STOP, " small"),
                esc(text::CHAT_LOOK_AGAIN)
            )
        ),
    )
}

/// How the last run of an AI program for this agent ended.
fn news(shared: &Shared, a: &Agent) -> String {
    match shared.writing.last(&scripts::key(&a.name)) {
        Some(Ended::Wrote { program, changed: None, .. }) => feedback(&text::script_wrote(program.shown()), true),
        Some(Ended::Wrote { program, .. }) => feedback(&text::script_wrote_change(program.shown()), true),
        Some(Ended::Failed { why, .. }) => feedback(&why, false),
        Some(Ended::Refused { program, why, .. }) => work_ui::answer(&text::write_refused(program.shown(), &why)),
        None => String::new(),
    }
}

/// The field for what the agent shall do, with a button for each AI program Klopf found
/// and the way to the form. Rendering it starts no program. Beside a script it is "Write
/// another one instead", folded.
fn ask(shared: &Shared, m: &AgentMaking, a: &Agent, scripted: bool) -> String {
    let edit = format!("/agents/{}/script?edit=1", a.name);
    let programs: Vec<Program> = writers::offered(shared).into_iter().map(|(p, _)| p).collect();
    let first = writing::choice(shared).filter(|p| programs.contains(p)).or(programs.first().copied());
    let label = text::script_what(&a.name);
    // With a script the form opens that one: it is changed there, not written anew.
    let yourself = |class: &str| {
        if scripted {
            String::new()
        } else {
            format!(r#"<a class="pill{class}" href="{}">{}</a>"#, esc(&edit), esc(text::WRITE_IT_YOURSELF))
        }
    };
    let keep = button("describe", text::CHAT_MAKE_KEEP, " small");
    let field = format!(
        r#"{}<input type="hidden" name="name" value="{}">{}"#,
        of(a),
        esc(&a.name),
        words_field(&label, &m.words)
    );
    let body = if programs.is_empty() {
        format!(
            r##"{field}<p class="quiet">{none} <a href="/advanced#writers-card">{where_}</a></p><div class="replies replies--left">{yourself}{keep}</div>"##,
            none = esc(text::WRITE_NONE_FOUND),
            where_ = esc(text::WRITE_WHERE_KLOPF_LOOKS),
            yourself = yourself(" pill--primary"),
        )
    } else {
        let buttons: String = programs
            .iter()
            .map(|p| {
                let class = if Some(*p) == first { " pill--primary" } else { "" };
                button(&format!("write:{}", p.command()), &text::write_with(p.shown()), class)
            })
            .collect();
        let names: Vec<&str> = programs.iter().map(|p| p.shown()).collect();
        let untested: Vec<&str> = programs.iter().filter(|p| !p.checked()).map(|p| p.shown()).collect();
        format!(
            r#"{field}<div class="replies replies--left">{buttons}{yourself}{keep}</div><p class="hint">{hint} {draft}</p>{untested}"#,
            yourself = yourself(""),
            hint = esc(&text::write_hint(&names)),
            draft = esc(text::CHAT_AGENT_HINT_DRAFT),
            untested = if untested.is_empty() {
                String::new()
            } else {
                format!(r#"<p class="hint">{}</p>"#, esc(&text::write_untested(&untested)))
            },
        )
    };
    let mut out = format!("{}{}", form(shared.token(), "make", &body), quiet(text::CHAT_AGENT_NEEDS));
    if !scripted {
        out.push_str(&quiet(text::CHAT_AGENT_YOURSELF_HINT));
        return out;
    }
    format!(
        r#"<details class="more" id="agent-more"{}><summary>{}</summary>{out}</details>"#,
        if m.words.is_empty() { "" } else { " open" },
        esc(text::SCRIPT_START_OVER)
    )
}

/// The contacts who may start the script of an agent with a message: ticked, and checked
/// with a PIN.
fn starters<'a>(a: &Agent, linked: &'a [Contact]) -> Vec<&'a Contact> {
    linked.iter().filter(|c| c.verified && a.on_message.triggers.contacts.contains(&c.device_id)).collect()
}

/// Who sees the agent and can write to it, and whose message starts its script: each
/// contact by itself, with the button that shows or hides the agent. "Nobody" is an answer.
fn reach(shared: &Shared, a: &Agent, linked: &[Contact]) -> String {
    let in_use = scripts::in_use(shared, a);
    let may: Vec<&str> = starters(a, linked).iter().map(|c| c.device_id.as_str()).collect();
    let mut out = format!("<h4>{}</h4>", esc(&text::chat_agent_reach(&a.name)));
    if a.visible_to_all() {
        out.push_str(&format!("<p>{}</p>", esc(&text::chat_agent_everyone_sees(&a.name))));
    } else if !linked.iter().any(|c| a.visible_to_contact(&c.device_id)) {
        out.push_str(&format!("<p>{}</p>", esc(&text::chat_agent_nobody_sees(&a.name))));
    }
    let mut rows = String::new();
    for c in linked {
        let sees = a.visible_to_contact(&c.device_id);
        let may_start = in_use && may.contains(&c.device_id.as_str());
        // Whoever does not see the agent cannot write to it, so nothing of theirs starts.
        let starts = match (sees, may_start) {
            (true, true) => text::CHAT_AGENT_STARTS,
            (true, false) => text::CHAT_AGENT_STARTS_NOT,
            (false, true) => text::CHAT_AGENT_MAY_START,
            (false, false) => "",
        };
        let who = c.display_name();
        let switch = if a.visible_to_all() {
            String::new()
        } else if sees {
            button(&format!("hide:{}", c.device_id), &text::chat_agent_hide_from(&who), " small")
        } else {
            button(&format!("show:{}", c.device_id), &text::script_show_to(&who), " small")
        };
        rows.push_str(&format!(
            r#"<li><span class="choices__who">{}</span><span class="quiet">{}{}{}</span>{}</li>"#,
            who_html(c, linked),
            esc(if sees { text::CHAT_AGENT_SEES } else { text::CHAT_AGENT_SEES_NOT }),
            if starts.is_empty() { "" } else { "; " },
            esc(starts),
            if switch.is_empty() {
                String::new()
            } else {
                form(shared.token(), "shortcuts", &format!("{}{switch}", of(a)))
            },
        ));
    }
    if !rows.is_empty() {
        out.push_str(&format!(r#"<ul class="choices">{rows}</ul>"#));
    }
    if !in_use {
        out.push_str(&quiet(text::CHAT_AGENT_NOTHING_STARTS));
    } else if a.on_message.triggers.own {
        out.push_str(&quiet(text::CHAT_AGENT_OWN_START));
    }
    out.push_str(&quiet(text::CHAT_AGENT_REACH_HINT));
    out.push_str(&quiet(&text::chat_agent_try(&a.name)));
    out
}

/// The agent: what it does with a message now, a draft that waits, what an AI program does
/// or did for it, the field for what it shall do, and who can reach it.
fn agent(shared: &Shared, m: &AgentMaking, a: &Agent, linked: &[Contact]) -> anyhow::Result<String> {
    let token = shared.token();
    let page = format!("/agents/{}/script", a.name);
    let draft = scripts::draft(shared, a)?;
    let used = scripts::used(shared, a)?;
    let now = shared.writing.now(&scripts::key(&a.name));
    let mut rest = note(m);
    if !a.description.is_empty() {
        rest.push_str(&format!(r#"<p class="quiet"><bdi>{}</bdi></p>"#, esc(&a.description)));
    }
    if let Some(s) = &used {
        let names: Vec<String> = starters(a, linked).iter().map(|c| c.display_name()).collect();
        rest.push_str(&format!(
            r##"<h4>{}</h4>{}<p>{}</p><div class="replies replies--left"><a class="pill small" href="{}#used">{}</a></div>{}"##,
            esc(text::SCRIPT_USED_TITLE),
            script_row(s, false),
            esc(&text::script_who(&names)),
            esc(&page),
            esc(text::CHAT_AGENT_ITS_PAGE),
            quiet(text::CHAT_AGENT_ITS_PAGE_HINT),
        ));
    }
    if let Some(s) = &draft {
        rest.push_str(&format!("<h4>{}</h4>{}", esc(text::SCRIPT_DRAFT_TITLE), script_row(s, false)));
    }
    if draft.is_none() && used.is_none() {
        rest.push_str(&format!("<p>{}</p>", esc(&state(shared, a)?)));
    }
    rest.push_str(&news(shared, a));
    match &now {
        Some(n) => rest.push_str(&writing_now(token, n)),
        None => {
            if draft.is_some() {
                rest.push_str(&form(
                    token,
                    "shortcuts",
                    &format!(
                        r##"{}{}<a class="pill small" href="{page}?edit=1">{}</a><a class="pill small" href="{page}#draft">{}</a>"##,
                        of(a),
                        button("review", text::CHAT_AGENT_REVIEW, " pill--primary"),
                        esc(text::CHAT_CHANGE_YOURSELF),
                        esc(text::CHAT_AGENT_DISCARD),
                        page = esc(&page),
                    ),
                ));
                rest.push_str(&quiet(&format!("{} {}", text::CHAT_AGENT_REVIEW_HINT, text::CHAT_AGENT_DISCARD_HINT)));
            }
            // Words the draft was written from are in it: the field for another one is empty.
            let from_these = draft.as_ref().and_then(|s| s.by.as_ref()).is_some_and(|by| by.words == m.words);
            let fresh = AgentMaking { words: if from_these { String::new() } else { m.words.clone() }, ..m.clone() };
            rest.push_str(&ask(shared, &fresh, a, draft.is_some() || used.is_some()));
        }
    }
    rest.push_str(&reach(shared, a, linked));
    rest.push_str(&form(
        token,
        "shortcuts",
        &format!(
            r##"<a class="pill small" href="/agents#agent-{}">{}</a>{}{}"##,
            esc(&a.name),
            esc(&text::chat_agent_on_page(&a.name)),
            button("new", text::CHAT_AGENT_ANOTHER, " small"),
            button("leave", text::CHAT_AGENT_LEAVE, " small"),
        ),
    ));
    Ok(card(
        Kind::Shows,
        &format!("{} <code>{}</code>", esc(text::chat_agent_title("").trim_end()), esc(&a.name)),
        &[],
        &rest,
    ))
}

/// Words about a change, and what they can be for. Nothing changed: a button starts the
/// program for the draft, or for a draft made from the script in use.
fn change(shared: &Shared, m: &AgentMaking, a: &Agent, linked: &[Contact]) -> anyhow::Result<String> {
    let Some(words) = &m.change else { return agent(shared, m, a, linked) };
    let token = shared.token();
    let draft = scripts::draft(shared, a)?;
    let used = scripts::used(shared, a)?;
    let offered: Vec<Program> = writers::offered(shared).into_iter().map(|(p, _)| p).collect();
    let running = shared.writing.now(&scripts::key(&a.name));
    let (of_card, script) = match (&draft, &used) {
        (Some(d), _) => ("draft", Some(d)),
        (None, Some(u)) => ("used", Some(u)),
        (None, None) => ("draft", None),
    };
    let mut rest = format!(r#"<p><bdi>{}</bdi></p>{}"#, esc(&text::chat_change_words(words)), note(m));
    let Some(script) = script else {
        rest.push_str(&quiet(text::CHAT_AGENT_NO_SCRIPT_NOW));
        rest.push_str(&form(
            token,
            "shortcuts",
            &format!(
                "{}{}",
                button("anew", text::CHAT_AGENT_ANEW, " pill--primary"),
                button("resume", text::CHAT_AGENT_GO_ON, "")
            ),
        ));
        return Ok(card(Kind::Asks, &esc(&text::chat_agent_change_title(&a.name)), &[], &rest));
    };
    rest.push_str(&quiet(text::CHAT_CHANGE_NOTHING_YET));
    // The program that wrote it changes it; where Klopf finds it no more, the first one.
    let program = script
        .by
        .as_ref()
        .and_then(|by| Program::parse(&by.program))
        .filter(|p| offered.contains(p))
        .or(offered.first().copied())
        .filter(|_| running.is_none());
    let by_program = match program {
        Some(p) => {
            let label = if of_card == "used" {
                text::chat_agent_change_used(p.shown())
            } else {
                text::chat_agent_change_draft(p.shown())
            };
            format!(
                r#"{}<input type="hidden" name="card" value="{of_card}">{}"#,
                of(a),
                button(&format!("revise:{}", p.command()), &label, " pill--primary")
            )
        }
        None => String::new(),
    };
    rest.push_str(&form(
        token,
        "shortcuts",
        &format!(
            r#"{by_program}<a class="pill" href="/agents/{}/script?edit=1">{}</a>"#,
            esc(&a.name),
            esc(text::CHAT_CHANGE_YOURSELF)
        ),
    ));
    if let Some(n) = &running {
        rest.push_str(&quiet(&text::chat_agent_wait(n.program.shown())));
    }
    if let Some(p) = program {
        rest.push_str(&quiet(&text::chat_agent_change_sends(p.shown())));
        if of_card == "used" {
            rest.push_str(&quiet(text::CHAT_AGENT_CHANGE_USED_HINT));
        }
    }
    rest.push_str(&form(
        token,
        "shortcuts",
        &format!("{}{}", button("anew", text::CHAT_AGENT_ANEW, ""), button("resume", text::CHAT_AGENT_GO_ON, "")),
    ));
    rest.push_str(&quiet(text::CHAT_AGENT_ANEW_HINT));
    Ok(card(Kind::Asks, &esc(&text::chat_agent_change_title(&a.name)), &[], &rest))
}

/// The whole script before it is used: its text, who wrote it and what it assumed, and who
/// may start it. "Use this script" carries the fingerprint of the text shown here.
/// `changed`: the person pressed "Use this script" for another text than the draft is now.
fn review(shared: &Shared, a: &Agent, linked: &[Contact], changed: bool) -> anyhow::Result<String> {
    let token = shared.token();
    let go_on = form(token, "shortcuts", &button("resume", text::CHAT_AGENT_GO_ON, ""));
    let Some(s) = scripts::draft(shared, a)? else {
        return Ok(card(
            Kind::Nothing,
            &esc(text::CHAT_AGENT_NO_DRAFT),
            &[&text::chat_agent_no_draft(&a.name), &state(shared, a)?],
            &go_on,
        ));
    };
    let replaces = scripts::in_use(shared, a);
    let use_it = if replaces { text::SCRIPT_USE_INSTEAD } else { text::SCRIPT_USE };
    let mut rest = script_row(&s, true);
    rest.push_str(&format!("<p>{}</p>", esc(text::CHAT_AGENT_REVIEW_RUNS)));
    if replaces {
        rest.push_str(&format!("<p>{}</p>", esc(&text::chat_agent_review_replaces(&a.name))));
    }
    match shared.writing.now(&scripts::key(&a.name)) {
        // It is used when the program that writes has ended.
        Some(n) => {
            rest.push_str(&quiet(&text::chat_agent_wait(n.program.shown())));
            rest.push_str(&go_on);
        }
        None => {
            rest.push_str(&form(
                token,
                "make",
                &format!(
                    r#"{}<input type="hidden" name="sha256" value="{}"><fieldset class="started-by"><legend>{}</legend>{}</fieldset><p class="hint">{}</p><div class="replies replies--left">{}{}{}</div>"#,
                    of(a),
                    esc(&s.sha256()),
                    esc(text::SCRIPT_WHO_TITLE),
                    run_ui::started_by(&a.on_message.triggers.contacts, linked),
                    esc(&text::chat_agent_review_what(use_it, &a.name)),
                    button("use", use_it, " pill--primary"),
                    button("resume", text::CHAT_REVIEW_EDIT, ""),
                    button("leave", text::CHAT_REVIEW_LEAVE, ""),
                ),
            ));
        }
    }
    Ok(if changed {
        card(Kind::Asks, &esc(text::CHAT_AGENT_CHANGED), &[text::CHAT_AGENT_CHANGED_WHAT], &rest)
    } else {
        card(Kind::Asks, &esc(&text::chat_agent_review_title(&a.name)), &[], &rest)
    })
}

/// What came of "Use this script".
fn used(
    shared: &Shared,
    m: &AgentMaking,
    a: &Agent,
    linked: &[Contact],
    outcome: &UseOutcome,
) -> anyhow::Result<String> {
    let token = shared.token();
    Ok(match outcome {
        // The agent, as it is now: its card says who may start the script and who sees it.
        UseOutcome::Used => agent(shared, m, a, linked)?,
        UseOutcome::Changed => review(shared, a, linked, true)?,
        UseOutcome::Nothing => card(
            Kind::Nothing,
            &esc(text::CHAT_AGENT_NO_DRAFT),
            &[&text::chat_agent_no_draft(&a.name), &state(shared, a)?],
            &form(token, "shortcuts", &button("resume", text::CHAT_AGENT_GO_ON, "")),
        ),
        UseOutcome::Failed(why) => card(
            Kind::Nothing,
            &esc(text::CHAT_AGENT_NOT_USED),
            &[],
            &format!(
                "<p>{}</p>{}",
                esc(why),
                form(
                    token,
                    "shortcuts",
                    &format!(
                        "{}{}{}",
                        of(a),
                        button("review", text::CHAT_AGENT_REVIEW, " pill--primary"),
                        button("resume", text::CHAT_AGENT_GO_ON, "")
                    )
                )
            ),
        ),
    })
}

/// "Cancel" was typed: what to leave. Leaving the agent, stopping the program that writes
/// and deleting the agent are three things; the last one is asked on the Agents page.
fn leave(shared: &Shared, a: Option<&Agent>) -> String {
    let mut buttons = button("resume", text::CHAT_AGENT_GO_ON, " pill--primary");
    buttons.push_str(&button("leave", text::CHAT_AGENT_LEAVE, ""));
    let hint = a.map(|a| text::chat_agent_leave_hint(&a.name));
    let mut lines = vec![text::CHAT_AGENT_LEAVE_WHAT, hint.as_deref().unwrap_or(text::CHAT_AGENT_LEAVE_NEW_HINT)];
    if let Some(a) = a {
        if let Some(n) = shared.writing.now(&scripts::key(&a.name)) {
            buttons.push_str(&button("stop", &text::chat_leave_stop(n.program.shown()), ""));
        }
        buttons.push_str(&format!(
            r##"<a class="pill" href="/agents#agent-{}">{}</a>"##,
            esc(&a.name),
            esc(&text::chat_agent_delete(&a.name))
        ));
        lines.push(text::CHAT_AGENT_DELETE_HINT);
    }
    card(Kind::Asks, &esc(text::CHAT_LEAVE_TITLE), &lines, &form(shared.token(), "shortcuts", &buttons))
}

/// Klopf waits for what the agent shall do, and the words read as something else too: it
/// asks. "Yes" takes them as what the agent shall do; a wish the rules read is a button.
fn unsure(shared: &Shared, words: &str, wishes: &[Intent]) -> String {
    let token = shared.token();
    let mut rest = format!(r#"<p><bdi>{}</bdi></p>"#, esc(&text::chat_change_words(words)));
    rest.push_str(&form(
        token,
        "shortcuts",
        &format!(
            "{}{}",
            button("take", text::CHAT_AGENT_UNSURE_YES, " pill--primary"),
            button("resume", text::CHAT_AGENT_GO_ON, "")
        ),
    ));
    let other: Vec<Intent> = wishes.iter().copied().filter(|i| *i != Intent::Agent).collect();
    if other.is_empty() {
        rest.push_str(&quiet(text::CHAT_UNSURE_ORDER));
    } else {
        rest.push_str(&format!(
            "<p>{}</p>{}",
            esc(text::CHAT_UNSURE_WISH),
            super::chat_ui::wishes(token, &other, None)
        ));
    }
    card(Kind::Asks, &esc(text::CHAT_AGENT_UNSURE_TITLE), &[], &rest)
}

/// The card for a step of the agent in the making.
pub(super) fn show(shared: &Shared, step: &Step, linked: &[Contact]) -> anyhow::Result<String> {
    let m = shared.chat.agent().unwrap_or_default();
    let a = current(shared)?;
    Ok(match (step, &a) {
        (Step::Agent(AgentAt::Left), _) => card(
            Kind::Shows,
            &esc(text::CHAT_AGENT_LEFT),
            &[text::CHAT_AGENT_LEFT_WHAT],
            &super::chat_ui::wishes(shared.token(), &Intent::SHORTCUTS, None),
        ),
        (Step::Agent(AgentAt::Leave), a) => leave(shared, a.as_ref()),
        (Step::Agent(AgentAt::Unsure(words, wishes)), _) => unsure(shared, words, wishes),
        // No agent of that name: the fields, with what was typed.
        (_, None) => describe(shared, &m, linked)?,
        (Step::Agent(AgentAt::Change), Some(a)) => change(shared, &m, a, linked)?,
        (Step::Agent(AgentAt::Review), Some(a)) => review(shared, a, linked, false)?,
        (Step::Agent(AgentAt::Used(outcome)), Some(a)) => used(shared, &m, a, linked, outcome)?,
        (_, Some(a)) => agent(shared, &m, a, linked)?,
    })
}

/// A tool was asked for while an agent is in the making, or the other way round: which to
/// go on with. Starting the other one drops only what was typed and is in no draft.
pub(super) fn switch(shared: &Shared, to: &To, all: &[Contact]) -> String {
    let token = shared.token();
    let name = |id: &String| all.iter().find(|c| &c.device_id == id).map(|c| c.display_name());
    let drops = |words: &str, change: &Option<String>| -> Vec<String> {
        [Some(words), change.as_deref()]
            .into_iter()
            .flatten()
            .filter(|w| !w.is_empty())
            .map(text::chat_switch_drops_words)
            .collect()
    };
    let (from, drops, buttons) = match to {
        To::Agent => {
            let m = shared.chat.making().unwrap_or_default();
            let who = m.who.as_ref().and_then(name);
            let buttons = format!(
                r#"<button class="pill pill--primary" name="make" value="resume">{}</button>{}"#,
                esc(text::CHAT_GO_ON),
                button("other", text::CHAT_SWITCH_AGENT, "")
            );
            (text::chat_switch_from_tool(who.as_deref()), drops(&m.words, &m.change), buttons)
        }
        To::Tool(who) => {
            let m = shared.chat.agent().unwrap_or_default();
            let who_name = who.as_ref().and_then(name);
            let buttons = format!(
                r#"{}<input type="hidden" name="who" value="{}"><button class="pill" name="make" value="other">{}</button>"#,
                button("resume", text::CHAT_AGENT_GO_ON, " pill--primary"),
                esc(who.as_deref().unwrap_or_default()),
                esc(&text::chat_switch_tool(who_name.as_deref()))
            );
            let mut gone = drops(&m.words, &m.change);
            if !m.on && !m.name.is_empty() {
                gone.insert(0, text::chat_switch_drops_name(&m.name));
            }
            (text::chat_switch_from_agent(&m.name), gone, buttons)
        }
    };
    card(
        Kind::Asks,
        &esc(text::CHAT_SWITCH_TITLE),
        &[&from, &text::chat_switch_drops(&drops), text::CHAT_TOOL_OR_AGENT],
        &form(token, "shortcuts", &buttons),
    )
}

/// "Go on with: the agent books", while the conversation is about something else and
/// something of the agent is begun.
pub(super) fn go_on(shared: &Shared) -> anyhow::Result<String> {
    let Some(m) = shared.chat.agent().filter(|_| shared.chat.agent_paused()) else { return Ok(String::new()) };
    if !now(shared)?.1 {
        return Ok(String::new());
    }
    Ok(form(shared.token(), "askbox__go-on", &button("resume", &text::chat_go_on_with_agent(&m.name), " small")))
}

/// Whether the page shall follow by itself: a program writes for the agent in the making.
pub(super) fn follows(shared: &Shared) -> anyhow::Result<bool> {
    Ok(current(shared)?.is_some_and(|a| shared.writing.now(&scripts::key(&a.name)).is_some()))
}

/// A button of the agent in the making. The turn is kept; the buttons that act do one thing
/// each, as the page that exists does it, and only for the agent their card was about.
pub(super) async fn act(
    shared: &Arc<Shared>,
    act: AgentAct,
    known: &[crate::daemon::chat::Known],
) -> anyhow::Result<()> {
    let said = Said::Agent(act.clone());
    let tell = |says: String, good: bool| shared.chat.with_agent(|m| m.note = Some((says, good)));
    // The agent the card was about is the one in the making, and it is one.
    let about = |named: &str| -> anyhow::Result<Option<Agent>> { Ok(current(shared)?.filter(|a| a.name == named)) };
    match &act {
        AgentAct::Add { .. } => {
            shared.chat.say(said, known);
            let Some(m) = shared.chat.agent() else { return Ok(()) };
            if m.name.is_empty() {
                tell(text::CHAT_AGENT_NAME_FIRST.to_owned(), false);
            } else if own(shared, &m.name)?.is_some() {
                // It is there: shown, never overwritten. A second click on "Add agent" for
                // the agent the conversation is about already is no news.
                let news = !m.on;
                shared.chat.with_agent(|m| {
                    m.on = true;
                    if news {
                        m.note = Some((text::chat_agent_this_is(&m.name), false));
                    }
                });
            } else {
                match agents::add(shared, &m.name, "")? {
                    Ok(a) => shared.chat.with_agent(|m| {
                        m.name = a.name.clone();
                        m.on = true;
                        m.note = Some((text::chat_agent_added(&a.name), true));
                    }),
                    Err(e) => tell(e.to_string(), false),
                }
            }
        }
        AgentAct::Use { agent, sha256, contacts } => {
            let _one = shared.chat.sending().lock().await;
            let Some(a) = about(agent)? else {
                shared.chat.say(said, known);
                tell(text::CHAT_AGENT_NOT_THIS.to_owned(), false);
                return Ok(());
            };
            let outcome = if scripts::draft(shared, &a)?.is_none() {
                UseOutcome::Nothing
            } else {
                match scripts::put_in_use(shared, &a, sha256, contacts.clone())? {
                    Ok(()) => UseOutcome::Used,
                    Err(why) if why == text::SCRIPT_NOT_WHAT_YOU_READ => UseOutcome::Changed,
                    Err(why) => UseOutcome::Failed(why),
                }
            };
            let went = outcome == UseOutcome::Used;
            shared.chat.did(said, Step::Agent(AgentAt::Used(outcome)));
            shared.chat.with_agent(|m| m.note = went.then(|| (text::chat_agent_in_use(&a.name), true)));
        }
        AgentAct::Show { agent, contact } | AgentAct::Hide { agent, contact } => {
            let visible = matches!(act, AgentAct::Show { .. });
            shared.chat.say(said, known);
            let Some(a) = about(agent)? else {
                tell(text::CHAT_AGENT_NOT_THIS.to_owned(), false);
                return Ok(());
            };
            let who = shared.store.contact(contact)?.map(|c| c.display_name()).unwrap_or_default();
            if save_switch(shared, &a.name, contact, visible)? {
                let says = if visible {
                    text::script_shown_to(&a.name, &who)
                } else {
                    text::chat_agent_hidden_from(&a.name, &who)
                };
                tell(says, true);
            }
        }
        AgentAct::Write { program, agent, .. } => {
            shared.chat.say(said, known);
            let (Some(m), Some(a)) = (shared.chat.agent(), about(agent)?) else {
                tell(text::CHAT_AGENT_NOT_THIS.to_owned(), false);
                return Ok(());
            };
            shared.writing.forget(&scripts::key(&a.name));
            if let Err(why) = scripts::write(shared, &a, program.command(), &m.words, None)? {
                tell(why, false);
            }
        }
        AgentAct::Revise { program, of, agent } => {
            // The words about a change, before the turn: the program gets them.
            let change = shared.chat.agent().and_then(|m| m.change).unwrap_or_default();
            shared.chat.say(said, known);
            let Some(a) = about(agent)? else {
                tell(text::CHAT_AGENT_NOT_THIS.to_owned(), false);
                return Ok(());
            };
            shared.writing.forget(&scripts::key(&a.name));
            let of = if of == "used" { "used" } else { "draft" };
            if let Err(why) = scripts::write(shared, &a, program.command(), &change, Some(of))? {
                tell(why, false);
            }
        }
        AgentAct::Stop => {
            // The page waits a moment for the end, so that it can say so without the script.
            if let Some(a) = current(shared)? {
                let key = scripts::key(&a.name);
                if writing::stop(shared, &key) {
                    for _ in 0..100 {
                        if shared.writing.now(&key).is_none() {
                            break;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                    }
                }
            }
            shared.chat.say(said, known);
        }
        AgentAct::Resume => {
            shared.chat.say(said, known);
        }
        _ => {
            shared.chat.say(said, known);
            // The person acts on the agent: the sentence about the last run goes.
            if let Some(a) = current(shared)? {
                shared.writing.forget(&scripts::key(&a.name));
            }
        }
    }
    Ok(())
}
