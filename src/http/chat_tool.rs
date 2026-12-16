//! The cards of the tool in the making (CHAT-SPEC, way D, C5), for [`super::chat_ui`].
//!
//! Every card is made from what this computer holds at that moment: the draft for the
//! contact ([`work::Draft`], the one the portal has), the run of an AI program that writes
//! for it, and the requests the person sent. Making a card asks nobody and changes nothing.
//!
//! What does more is a button, and each as the draft's page does it: "Write it with …" and
//! "Let … change it" start the person's AI program for the draft ([`writing::start`]),
//! "Stop" ends it, and "Send to …" hands the draft to the contact's computer
//! ([`work::send_draft_as`]). "Send" stands only under the whole proposal and names the
//! version shown there: a draft that changed since is shown again, and not sent.

use std::{collections::BTreeMap, sync::Arc};

use super::{
    chat_ui::{Kind, card, no_tool, nobody, not_heard, who_html, wishes},
    conversation::runs_html,
    html::{esc, feedback},
    text, work_ui,
};
use crate::{
    daemon::{
        Shared,
        chat::{Intent, Making, Outcome},
        work::{self, Asked, Draft},
        writers::{self, Program},
        writing::{self, Ended},
        written,
    },
    store::Contact,
    tasks::{
        proposal::{OpSpec, TaskPart, code, state},
        toolbox::Tool,
    },
};

fn make_form(token: &str, class: &str, inner: &str) -> String {
    format!(
        r#"<form method="post" action="/chat" class="{class}"><input type="hidden" name="token" value="{}">{inner}</form>"#,
        esc(token)
    )
}

fn make_button(value: &str, label: &str, class: &str) -> String {
    format!(r#"<button class="pill{class}" name="make" value="{}">{}</button>"#, esc(value), esc(label))
}

/// The field for what the computer shall do.
fn words_field(id: &str, label: &str, words: &str, hide_label: bool) -> String {
    format!(
        r#"<label for="{id}"{hide}>{label}</label><textarea id="{id}" name="words" rows="3" maxlength="{max}" placeholder="{example}">{words}</textarea>"#,
        hide = if hide_label { r#" class="visually-hidden""# } else { "" },
        label = esc(label),
        max = crate::daemon::chat::making::MAX_WORDS,
        example = esc(text::CHAT_MAKE_EXAMPLE),
        words = esc(words),
    )
}

fn quiet(says: &str) -> String {
    if says.is_empty() { String::new() } else { format!(r#"<p class="quiet">{}</p>"#, esc(says)) }
}

/// "A new tool", with nobody chosen: what it shall do, and whose computer. A contact the
/// person cannot propose to now is named with the reason, and is no button.
pub(super) fn describe(shared: &Shared, m: &Making, all: &[Contact]) -> anyhow::Result<String> {
    if all.is_empty() {
        return Ok(nobody());
    }
    let mut can = String::new();
    let mut cannot = String::new();
    for c in all {
        match no_tool(shared, c)? {
            None => can.push_str(&format!(
                r#"<button class="pill" name="who" value="{}"><span>{}</span></button>"#,
                esc(&c.device_id),
                who_html(c, all)
            )),
            Some(reason) => cannot.push_str(&format!(
                r#"<li><span class="choices__who">{}</span><span class="quiet">{reason}</span></li>"#,
                who_html(c, all)
            )),
        }
    }
    let not_now = |head: &str| format!(r#"<p>{}</p><ul class="choices">{cannot}</ul>"#, esc(head));
    if can.is_empty() {
        return Ok(card(
            Kind::Shows,
            &esc(text::CHAT_MAKE_TITLE),
            &[text::CHAT_TOOL_HINT],
            &not_now(text::CHAT_TOOL_NOBODY),
        ));
    }
    let said = !m.words.is_empty();
    let form = make_form(
        shared.token(),
        "make",
        &format!(
            r#"<input type="hidden" name="make" value="describe">{field}{hint}<h4>{whose}</h4><div class="shortcuts">{can}</div><div class="replies replies--left"><button class="pill small">{keep}</button></div>"#,
            field = words_field("make-words", text::CHAT_MAKE_WORDS, &m.words, false),
            hint = if said {
                String::new()
            } else {
                format!(r#"<p class="hint">{}</p>"#, esc(text::CHAT_MAKE_WORDS_HINT))
            },
            whose = esc(text::CHAT_MAKE_WHOSE),
            keep = esc(text::CHAT_MAKE_KEEP),
        ),
    );
    let rest = format!(
        "{form}{}{}",
        quiet(text::CHAT_MAKE_WORDS_KEPT),
        if cannot.is_empty() { String::new() } else { not_now(text::CHAT_TOOL_NOT_NOW) }
    );
    let title = if said { text::CHAT_TOOL_TITLE } else { text::CHAT_MAKE_TITLE };
    Ok(card(Kind::Asks, &esc(title), &[text::CHAT_MAKE_WHAT], &rest))
}

/// The sentence of an operation of a task, with the values the task fixes.
fn op_line(tools: &BTreeMap<String, Tool>, o: &OpSpec) -> String {
    let fixed: BTreeMap<String, String> = o.fix.iter().map(|(k, v)| (k.clone(), work_ui::shown(v))).collect();
    let says = match tools.get(&o.tool) {
        Some(t) => format!("{} {}", t.kind.sign(), t.sentence(&fixed)),
        None => o.tool.clone(),
    };
    format!("<li>{}</li>", esc(says.trim()))
}

/// Every part of a draft, one line each. `full`: as the proposal that goes out, with how
/// each tool runs and the program it brings, folded.
fn parts(shared: &Shared, c: &Contact, d: &Draft, full: bool) -> anyhow::Result<String> {
    let who = c.display_name();
    let known = work::known_tools(shared, &c.device_id)?;
    let mut tools = known.clone();
    for t in &d.tools {
        tools.insert(t.name.clone(), t.clone());
    }
    let mut out = String::new();
    for t in &d.tools {
        let source = t.source.as_deref();
        let is_written = source.and_then(written::name_of).is_some();
        let mark = d.written_by.get(&t.name);
        let text_of = d.texts.get(&t.name).filter(|_| is_written);
        let mut below = quiet(&text::draft_thing(source, is_written && mark.is_none(), known.contains_key(&t.name)));
        if full {
            below.push_str(&runs_html(&t.run, &[]));
            if let Some(program) = text_of {
                below.push_str(&format!(
                    r#"<details class="program"><summary>{}</summary><pre class="code">{}</pre></details>"#,
                    esc(&text::chat_review_program(program.lines().count())),
                    esc(program)
                ));
            }
        }
        if let Some(m) = mark {
            below.push_str(&work_ui::written_by(m, t.kind, text_of.map(String::as_str)));
        }
        out.push_str(&format!(
            r#"<li class="line">{}<span>{}{}{below}</span></li>"#,
            work_ui::icon(t.kind),
            work_ui::sign(t.kind),
            esc(&t.sentence(&Default::default())),
        ));
    }
    for name in &d.remove {
        let label = known.get(name).map(|t| t.sentence(&Default::default())).unwrap_or_else(|| name.clone());
        out.push_str(&format!(
            r#"<li class="line"><span>{}{}</span></li>"#,
            esc(&text::chat_review_gives_back(&label)),
            quiet(&text::draft_take_away(&who))
        ));
    }
    let task = |title: String, t: &TaskPart, why: &str| {
        let ops: String = t.ops.iter().map(|o| op_line(&tools, o)).collect();
        let reads = if t.purpose.is_empty() { String::new() } else { text::they_read(&who, &t.purpose) };
        format!(
            r#"<li class="line"><span>{}<ul class="work-ops">{ops}</ul>{}{}</span></li>"#,
            esc(&title),
            quiet(&reads),
            quiet(why)
        )
    };
    if let Some(t) = &d.task {
        // A task Klopf added says why it is there.
        let why = if d.task_auto && d.tools.iter().any(|t| t.kind != crate::tasks::toolbox::Kind::Read) {
            text::TASK_ADDED
        } else {
            ""
        };
        out.push_str(&task(text::chat_review_task(&t.name, t.days.unwrap_or(1)), t, why));
    }
    if let Some(t) = &d.change {
        out.push_str(&task(text::chat_review_change(&t.name, t.days), t, ""));
    }
    Ok(format!(r#"<ul class="lines">{out}</ul>"#))
}

fn count(d: &Draft) -> usize {
    d.tools.len() + d.remove.len() + usize::from(d.task.is_some()) + usize::from(d.change.is_some())
}

/// The last tools or change of a task that went to this contact.
fn last(shared: &Shared, c: &Contact) -> anyhow::Result<Option<work::Request>> {
    let all = work::requests(shared, &c.device_id)?;
    Ok(all.into_iter().rev().find(|r| matches!(r.asked, Asked::Propose(_) | Asked::Change(_))))
}

/// What the person sent last to this contact, and where it stands: not delivered yet,
/// delivered and not decided, approved, declined, or no longer current. Read from the
/// messages; nothing here comes from an AI program.
fn status(shared: &Shared, c: &Contact) -> anyhow::Result<String> {
    let who = c.display_name();
    let known = work::known_tools(shared, &c.device_id)?;
    let Some(r) = last(shared, c)? else { return Ok(String::new()) };
    let plain = |t: &Tool| format!("{}{}", work_ui::sign(t.kind), t.sentence(&Default::default()));
    let lines: Vec<String> = match &r.asked {
        Asked::Propose(p) => {
            let mut out: Vec<String> = p.tools.iter().map(&plain).collect();
            out.extend(
                p.remove
                    .iter()
                    .map(|n| text::chat_review_gives_back(&known.get(n).map(&plain).unwrap_or_else(|| n.clone()))),
            );
            out.extend(p.task.as_ref().map(|t| text::draft_task(&t.name, t.days.unwrap_or(1))));
            out
        }
        Asked::Change(t) => vec![text::draft_change(&t.name, t.days)],
        _ => vec![],
    };
    let at = work_ui::time(&r.message.created_at);
    let says = match &r.outcome {
        None if r.message.state == "queued" => text::chat_status_queued(&who, &at),
        None => text::chat_status_waits(&who, &at),
        Some(work::Outcome::NotDelivered { .. }) => text::not_delivered(&who),
        Some(work::Outcome::Answered { answer, .. }) => match answer.state.as_str() {
            state::APPROVED | state::DONE => text::chat_status_approved(&who),
            state::DECLINED => text::they_declined(&who),
            state::EXPIRED => text::work_refusal(code::EXPIRED, None, &who),
            _ => text::klopf_refused_it(
                &who,
                &text::work_refusal(answer.error.as_deref().unwrap_or_default(), answer.reason.as_deref(), &who),
            ),
        },
    };
    let items: String = lines.iter().map(|l| format!("<li>{}</li>", esc(l))).collect();
    Ok(format!(
        r#"<div class="sent-last"><p class="quiet">{}</p><ul class="work-ops">{items}</ul><p>{}</p></div>"#,
        esc(text::CHAT_SENT_LAST),
        esc(&says)
    ))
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
        make_form(
            token,
            "shortcuts",
            &format!(
                r##"{}<a class="pill small" href="/#last">{}</a>"##,
                make_button("stop", text::WRITE_STOP, " small"),
                esc(text::CHAT_LOOK_AGAIN)
            )
        ),
    )
}

/// The field for what the computer shall do, with a button for each AI program Klopf found
/// and the way to the form. Rendering it starts no program.
fn ask(shared: &Shared, m: &Making, c: &Contact, d: &Draft) -> String {
    let who = c.display_name();
    let form = format!("/contacts/{}/work/new", c.device_id);
    // Words a tool of the draft was written from are used up: the field starts empty.
    let used = d.written_by.values().any(|w| w.words == m.words);
    let words = if used { "" } else { m.words.as_str() };
    let programs: Vec<Program> = writers::offered(shared).into_iter().map(|(p, _)| p).collect();
    let first = writing::choice(shared).filter(|p| programs.contains(p)).or(programs.first().copied());
    let label = if d.is_empty() { text::what_should_do(&who) } else { text::chat_make_one_more(&who) };
    let yourself =
        |class: &str| format!(r#"<a class="pill{class}" href="{}">{}</a>"#, esc(&form), esc(text::WRITE_IT_YOURSELF));
    let body = if programs.is_empty() {
        format!(
            r##"{field}<p class="quiet">{none} <a href="/advanced#writers-card">{where_}</a></p><div class="replies replies--left">{yourself}{keep}</div>"##,
            field = words_field("make-words", &label, words, false),
            none = esc(text::WRITE_NONE_FOUND),
            where_ = esc(text::WRITE_WHERE_KLOPF_LOOKS),
            yourself = yourself(" pill--primary"),
            keep = make_button("describe", text::CHAT_MAKE_KEEP, " small"),
        )
    } else {
        let buttons: String = programs
            .iter()
            .map(|p| {
                let class = if Some(*p) == first { " pill--primary" } else { "" };
                make_button(&format!("write:{}", p.command()), &text::write_with(p.shown()), class)
            })
            .collect();
        let names: Vec<&str> = programs.iter().map(|p| p.shown()).collect();
        let untested: Vec<&str> = programs.iter().filter(|p| !p.checked()).map(|p| p.shown()).collect();
        format!(
            r#"{field}<div class="replies replies--left">{buttons}{yourself}{keep}</div><p class="hint">{hint} {draft}</p>{untested}"#,
            field = words_field("make-words", &label, words, false),
            yourself = yourself(""),
            keep = make_button("describe", text::CHAT_MAKE_KEEP, " small"),
            hint = esc(&text::write_hint(&names)),
            draft = esc(text::WRITE_HINT_DRAFT),
            untested = if untested.is_empty() {
                String::new()
            } else {
                format!(r#"<p class="hint">{}</p>"#, esc(&text::write_untested(&untested)))
            },
        )
    };
    let form = format!("{}{}", make_form(shared.token(), "make", &body), quiet(text::CHAT_MAKE_YOURSELF_HINT));
    // With a draft, one more tool is a second step: folded until there are words for it.
    if d.is_empty() || !words.is_empty() || m.note.is_some() {
        return form;
    }
    format!(r#"<details class="more" id="make-more"><summary>{}</summary>{form}</details>"#, esc(&label))
}

/// How the last run of an AI program for this draft ended.
fn news(shared: &Shared, c: &Contact) -> String {
    match shared.writing.last(&c.device_id) {
        Some(Ended::Wrote { program, things, changed: None }) => feedback(&text::wrote(program.shown(), things), true),
        Some(Ended::Wrote { program, .. }) => feedback(&text::wrote_change(program.shown()), true),
        Some(Ended::Failed { why, .. }) => feedback(&why, false),
        Some(Ended::Refused { program, why, .. }) => work_ui::answer(&text::write_refused(program.shown(), &why)),
        None => String::new(),
    }
}

fn parts_link(c: &Contact) -> String {
    format!(r##"<a class="pill" href="/contacts/{}/work#draft">{}</a>"##, esc(&c.device_id), esc(text::CHAT_MAKE_PARTS))
}

/// The tool for one contact's computer: the draft that exists, what an AI program does or
/// did for it, the field for what the computer shall do, and the way to the whole proposal.
/// A draft that is there is shown, never replaced.
pub(super) fn draft(shared: &Shared, m: &Making, c: &Contact, all: &[Contact]) -> anyhow::Result<String> {
    let who = c.display_name();
    // Right after a start: the draft is here, and what one may do there is being asked.
    if not_heard(shared, c)? {
        let d = work::draft(shared, &c.device_id)?;
        let holds = if d.is_empty() {
            String::new()
        } else {
            format!("<p>{}</p>{}", esc(text::CHAT_MAKE_HOLDS), parts(shared, c, &d, false)?)
        };
        return Ok(card(
            Kind::Shows,
            &format!("{} {}", esc(text::CHAT_TOOL_FOR), who_html(c, all)),
            &[],
            &format!(
                r#"{holds}<p>{}</p><p class="quiet">{}</p><div class="replies replies--left"><a class="pill" href="/contacts/{}/work">{}</a></div>"#,
                esc(&text::chat_tool_asking(&who)),
                esc(&text::chat_tool_asking_off(&who)),
                esc(&c.device_id),
                esc(&text::work_on(&who))
            ),
        ));
    }
    if let Some(reason) = no_tool(shared, c)? {
        return Ok(card(
            Kind::Shows,
            &esc(&text::chat_tool_not_for(&who)),
            &[],
            &format!(r#"<p class="quiet">{reason}</p>"#),
        ));
    }
    let token = shared.token();
    let d = work::draft(shared, &c.device_id)?;
    let title = format!(
        "{} · {}",
        who_html(c, all),
        esc(if d.is_empty() { text::CHAT_MAKE_NO_DRAFT } else { text::CHAT_MAKE_NOT_SENT })
    );
    let mut rest = String::new();
    if !d.is_empty() {
        rest.push_str(&format!("<p>{}</p>{}", esc(text::CHAT_MAKE_HOLDS), parts(shared, c, &d, false)?));
    }
    rest.push_str(&news(shared, c));
    if let Some(note) = &m.note {
        rest.push_str(&feedback(note, false));
    }
    match shared.writing.now(&c.device_id) {
        Some(n) => rest.push_str(&writing_now(token, &n)),
        None => {
            if !d.is_empty() {
                rest.push_str(&make_form(
                    token,
                    "shortcuts",
                    &format!("{}{}", make_button("review", text::CHAT_MAKE_REVIEW, " pill--primary"), parts_link(c)),
                ));
                rest.push_str(&quiet(&format!(
                    "{} {} {}",
                    text::CHAT_MAKE_REVIEW_HINT,
                    text::chat_make_parts_asks(&who),
                    text::CHAT_MAKE_DRAFT_KEPT
                )));
            }
            rest.push_str(&ask(shared, m, c, &d));
        }
    }
    rest.push_str(&status(shared, c)?);
    Ok(card(Kind::Shows, &title, &[], &rest))
}

/// Words about a change, and what they can be for. Nothing changed: a button starts the
/// program that wrote the tool, or takes the words for one more tool.
pub(super) fn change(shared: &Shared, m: &Making, c: &Contact, all: &[Contact]) -> anyhow::Result<String> {
    let Some(words) = &m.change else { return draft(shared, m, c, all) };
    let token = shared.token();
    let d = work::draft(shared, &c.device_id)?;
    let offered: Vec<Program> = writers::offered(shared).into_iter().map(|(p, _)| p).collect();
    let running = shared.writing.now(&c.device_id);
    let mut rows = String::new();
    let mut asked: Vec<&str> = vec![];
    for t in d.tools.iter().filter(|t| d.written_by.contains_key(&t.name)) {
        let label = t.sentence(&Default::default());
        let label = label.trim_end_matches('.');
        // The program that wrote it changes it; where Klopf finds it no more, the first one.
        let program = d
            .written_by
            .get(&t.name)
            .and_then(|w| Program::parse(&w.program))
            .filter(|p| offered.contains(p))
            .or(offered.first().copied());
        let by_program = match program.filter(|_| running.is_none()) {
            Some(p) => {
                if !asked.contains(&p.shown()) {
                    asked.push(p.shown());
                }
                format!(
                    r#"<input type="hidden" name="tool" value="{}">{}"#,
                    esc(&t.name),
                    make_button(
                        &format!("revise:{}", p.command()),
                        &text::chat_change_with(p.shown(), label),
                        " pill--primary"
                    )
                )
            }
            None => String::new(),
        };
        let edit = format!("/contacts/{}/work/new?edit={}", c.device_id, super::ui::url_encode(&t.name));
        rows.push_str(&make_form(
            token,
            "shortcuts",
            &format!(r#"{by_program}<a class="pill" href="{}">{}</a>"#, esc(&edit), esc(text::CHAT_CHANGE_YOURSELF)),
        ));
    }
    let mut rest = format!(r#"<p><bdi>{}</bdi></p>"#, esc(&text::chat_change_words(words)));
    if let Some(note) = &m.note {
        rest.push_str(&feedback(note, false));
    }
    rest.push_str(&quiet(if rows.is_empty() { text::CHAT_CHANGE_GONE } else { text::CHAT_CHANGE_NOTHING_YET }));
    rest.push_str(&rows);
    if let Some(n) = &running {
        rest.push_str(&quiet(&text::chat_make_writing_wait(n.program.shown())));
    }
    for p in asked {
        rest.push_str(&quiet(&text::chat_change_sends(p)));
    }
    rest.push_str(&make_form(
        token,
        "shortcuts",
        &format!("{}{}", make_button("anew", text::CHAT_CHANGE_ANEW, ""), make_button("resume", text::CHAT_GO_ON, "")),
    ));
    Ok(card(Kind::Asks, &format!("{} {}", esc(text::CHAT_CHANGE_TITLE), who_html(c, all)), &[], &rest))
}

/// The whole proposal before it goes: every part of the draft, also those made elsewhere,
/// each tool with how it runs. "Send to …" carries the version shown here.
/// `changed`: the person pressed "Send" for another version than the draft is now.
pub(super) fn review(shared: &Shared, c: &Contact, all: &[Contact], changed: bool) -> anyhow::Result<String> {
    let who = c.display_name();
    let token = shared.token();
    let d = work::draft(shared, &c.device_id)?;
    let go_on = make_form(token, "shortcuts", &make_button("resume", text::CHAT_GO_ON, ""));
    if d.is_empty() {
        return Ok(card(
            Kind::Nothing,
            &format!("{} {}", esc(text::CHAT_REVIEW_TITLE), who_html(c, all)),
            &[text::CHAT_REVIEW_EMPTY],
            &format!("{}{go_on}", status(shared, c)?),
        ));
    }
    let mut rest = parts(shared, c, &d, true)?;
    rest.push_str(&quiet(&text::chat_review_parts(count(&d))));
    rest.push_str(&format!("<p>{}</p>", esc(&text::chat_review_what(&who))));
    match shared.writing.now(&c.device_id) {
        // It goes when the program that writes has ended.
        Some(n) => {
            rest.push_str(&quiet(&text::chat_make_writing_wait(n.program.shown())));
            rest.push_str(&go_on);
        }
        None => rest.push_str(&make_form(
            token,
            "shortcuts",
            &format!(
                r#"<input type="hidden" name="version" value="{}">{}{}{}"#,
                esc(&work::version(&c.device_id, &d)),
                make_button("send", &text::send_to(&who), " pill--primary"),
                make_button("resume", text::CHAT_REVIEW_EDIT, ""),
                make_button("leave", text::CHAT_REVIEW_LEAVE, ""),
            ),
        )),
    }
    Ok(if changed {
        card(Kind::Asks, &esc(text::CHAT_REVIEW_CHANGED), &[text::CHAT_REVIEW_CHANGED_WHAT], &rest)
    } else {
        card(Kind::Asks, &format!("{} {}", esc(text::CHAT_REVIEW_TITLE), who_html(c, all)), &[], &rest)
    })
}

/// What came of "Send to …". "Sent" says where it stands, from the messages: sent is not
/// delivered, delivered is not approved, and approved is not run.
pub(super) fn sent(shared: &Shared, c: &Contact, all: &[Contact], outcome: &Outcome) -> anyhow::Result<String> {
    let who = c.display_name();
    let token = shared.token();
    Ok(match outcome {
        Outcome::Went => card(
            Kind::Shows,
            &format!("{} {}", esc(text::CHAT_SENT_TITLE), who_html(c, all)),
            // Only while nothing came back: after an answer it would contradict what the card says.
            if last(shared, c)?.is_some_and(|r| r.outcome.is_some()) {
                &[][..]
            } else {
                &[text::CHAT_SENT_NOT_APPROVED][..]
            },
            &format!(
                r#"{}<div class="replies replies--left"><a class="pill" href="/contacts/{}/work">{}</a></div>"#,
                status(shared, c)?,
                esc(&c.device_id),
                esc(&text::work_on(&who))
            ),
        ),
        Outcome::Nothing => card(
            Kind::Nothing,
            &esc(text::CHAT_SENT_NOTHING),
            &[&text::chat_sent_nothing(&who)],
            &format!(
                "{}{}",
                status(shared, c)?,
                make_form(token, "shortcuts", &make_button("resume", text::CHAT_GO_ON, ""))
            ),
        ),
        Outcome::Changed => review(shared, c, all, true)?,
        Outcome::Failed(why) => card(
            Kind::Nothing,
            &esc(text::CHAT_NOT_SENT),
            &[],
            &format!(
                "<p>{}</p>{}{}",
                esc(why),
                status(shared, c)?,
                make_form(
                    token,
                    "shortcuts",
                    &format!(
                        "{}{}",
                        make_button("review", text::CHAT_MAKE_REVIEW, " pill--primary"),
                        make_button("resume", text::CHAT_GO_ON, "")
                    )
                )
            ),
        ),
    })
}

/// A tool for someone else was asked for while one is in the making: which to go on with.
/// Nothing moves from one draft to another.
pub(super) fn second(shared: &Shared, c: &Contact, new: &Contact, all: &[Contact]) -> String {
    let (now, other) = (c.display_name(), new.display_name());
    let buttons = format!(
        r#"<input type="hidden" name="who" value="{}">{}{}{}"#,
        esc(&new.device_id),
        make_button("resume", &text::chat_second_go_on(&now), " pill--primary"),
        make_button("other", &text::chat_second_start(&other), ""),
        make_button("leave", text::CHAT_LEAVE_TOOL, ""),
    );
    card(
        Kind::Asks,
        &format!("{} {}", esc(text::CHAT_SECOND_TITLE), who_html(c, all)),
        &[&text::chat_second_what(&now, &other), &text::chat_second_drops(&now)],
        &make_form(shared.token(), "shortcuts", &buttons),
    )
}

/// "Cancel" was typed: what to leave. Leaving the tool, stopping the program that writes
/// and throwing the draft away are three things; the last one is asked on the draft's page.
pub(super) fn leave(shared: &Shared, c: Option<&Contact>) -> anyhow::Result<String> {
    let mut buttons = make_button("resume", text::CHAT_GO_ON, " pill--primary");
    buttons.push_str(&make_button("leave", text::CHAT_LEAVE_TOOL, ""));
    let mut lines = vec![text::CHAT_LEAVE_WHAT, text::CHAT_LEAVE_TOOL_HINT];
    if let Some(c) = c {
        if let Some(n) = shared.writing.now(&c.device_id) {
            buttons.push_str(&make_button("stop", &text::chat_leave_stop(n.program.shown()), ""));
        }
        if !work::draft(shared, &c.device_id)?.is_empty() {
            buttons.push_str(&format!(
                r##"<a class="pill" href="/contacts/{}/work#draft">{}</a>"##,
                esc(&c.device_id),
                esc(text::CHAT_LEAVE_DISCARD)
            ));
            lines.push(text::CHAT_LEAVE_DISCARD_HINT);
        }
    }
    Ok(card(Kind::Asks, &esc(text::CHAT_LEAVE_TITLE), &lines, &make_form(shared.token(), "shortcuts", &buttons)))
}

/// Klopf waits for what the tool shall do, and the words read as something else too: it
/// asks. "Yes" takes them as what the tool shall do; a wish the rules read is a button.
pub(super) fn unsure(shared: &Shared, words: &str, wishes_read: &[Intent], who: Option<&str>) -> String {
    let token = shared.token();
    let mut rest = format!(
        r#"<p><bdi>“{}”</bdi></p>{}"#,
        esc(words),
        make_form(token, "shortcuts", &make_button("take", text::CHAT_UNSURE_YES, " pill--primary"))
    );
    if wishes_read.is_empty() {
        rest.push_str(&quiet(text::CHAT_UNSURE_ORDER));
    } else {
        rest.push_str(&quiet(text::CHAT_UNSURE_WISH));
        rest.push_str(&wishes(token, wishes_read, who));
    }
    card(Kind::Asks, &esc(text::CHAT_UNSURE_TITLE), &[], &rest)
}

/// Whether something of the tool in the making is begun: words, a draft, or a program
/// that writes.
pub(super) fn begun(shared: &Shared, all: &[Contact]) -> anyhow::Result<bool> {
    let Some(m) = shared.chat.making() else { return Ok(false) };
    let c = m.who.as_ref().and_then(|id| all.iter().find(|c| &c.device_id == id));
    Ok(!m.words.is_empty()
        || m.change.is_some()
        || match c {
            Some(c) => shared.writing.now(&c.device_id).is_some() || !work::draft(shared, &c.device_id)?.is_empty(),
            None => false,
        })
}

/// "Go on with: the tool for Anna", while the conversation is about something else.
pub(super) fn go_on(shared: &Shared, all: &[Contact]) -> anyhow::Result<String> {
    let Some(m) = shared.chat.making().filter(|_| shared.chat.paused()) else { return Ok(String::new()) };
    let c = m.who.as_ref().and_then(|id| all.iter().find(|c| &c.device_id == id));
    if !begun(shared, all)? {
        return Ok(String::new());
    }
    let who = c.map(|c| c.display_name());
    Ok(make_form(
        shared.token(),
        "askbox__go-on",
        &make_button("resume", &text::chat_go_on_with(who.as_deref()), " small"),
    ))
}

/// "Send to …": the draft goes if it is the version the person read, as the draft's page
/// sends it. One at a time: a second click waits for the first, and then finds the draft
/// empty.
pub(super) async fn send(shared: &Arc<Shared>, c: &Contact, version: &str) -> anyhow::Result<Outcome> {
    let _one = shared.chat.sending().lock().await;
    let who = c.display_name();
    if c.locked {
        return Ok(Outcome::Failed(text::locked_banner(&who)));
    }
    if let Some(why) = work_ui::why_not(shared, c)? {
        return Ok(Outcome::Failed(why));
    }
    if let Some(n) = shared.writing.now(&c.device_id) {
        return Ok(Outcome::Failed(text::chat_make_writing_wait(n.program.shown())));
    }
    let d = work::draft(shared, &c.device_id)?;
    if d.is_empty() {
        return Ok(Outcome::Nothing);
    }
    if work::version(&c.device_id, &d) != version {
        return Ok(Outcome::Changed);
    }
    if let Err(why) = work::place_written(shared, c).await? {
        return Ok(Outcome::Failed(text::draft_not_sent(&why)));
    }
    Ok(match work::send_draft_as(shared, c, version)? {
        Ok(true) => Outcome::Went,
        Ok(false) => Outcome::Changed,
        // The draft's page sends the tools first and the change of a task after them. Where
        // the second one fails, the card says what went.
        Err(e) if work::version(&c.device_id, &work::draft(shared, &c.device_id)?) != version => {
            Outcome::Failed(text::chat_sent_in_part(&who, &e.to_string()))
        }
        Err(e) => Outcome::Failed(text::draft_not_sent(&e.to_string())),
    })
}

/// "Write it with …" and "Let … change it": starts the person's AI program for the draft,
/// after the checks of the draft's page. `Err` is why it did not start.
pub(super) fn start(
    shared: &Arc<Shared>,
    c: &Contact,
    program: Program,
    words: &str,
    of: Option<&str>,
) -> anyhow::Result<Result<(), String>> {
    if c.locked {
        return Ok(Err(text::locked_banner(&c.display_name())));
    }
    if let Some(why) = work_ui::why_not(shared, c)? {
        return Ok(Err(why));
    }
    writing::start(shared, c, program.command(), words, of)
}
