//! Apps and the tools on a contact's computer (SPEC-APPS, "Tools of a contact"): an app does
//! there what the person may do there, with the contacts ticked for it. The list is the one of
//! the person's page "What you may do on Ben's computer". A call goes out as the app's own
//! agent, so the contact sees who it was, and the contact's Klopf checks it like any other.

use std::{collections::BTreeMap, time::Duration};

use anyhow::Result;
use serde_json::{Map, Value};

use super::{
    Shared,
    calls::{self, CallSent},
    messages::By,
    work::{self, TaskState},
};
use crate::{
    store::{Contact, Message},
    tasks::{
        DIAGNOSE_AGENT,
        call::{CallAnswer, Op, ParamHelp, help},
        toolbox::{Kind, Param},
    },
};

/// How long the list waits for the contact's computer before it shows what is known.
const ASK_WAIT: Duration = Duration::from_secs(8);

/// One tool the app may use there.
#[derive(Debug, Clone)]
pub struct Offered {
    /// The agent there that takes the call: a task's, or `diagnose`.
    pub agent: String,
    pub name: String,
    pub kind: Kind,
    /// What it does, with ‹name› for each value to give.
    pub label: String,
    pub params: BTreeMap<String, Value>,
    /// The task it belongs to; none for a look at any time.
    pub task: Option<String>,
    pub until: Option<String>,
    pub locked: bool,
}

/// What one value must be: the type with its limits where they are known, and a sentence.
fn described(help: &ParamHelp, full: Option<&Param>) -> Value {
    let mut v = full.and_then(|p| serde_json::to_value(p).ok()).unwrap_or_else(|| serde_json::json!({}));
    v["type"] = help.ty.clone().into();
    v["expected"] = help.expected.clone().into();
    if let Some(d) = &help.default {
        v["default"] = d.clone();
    }
    v
}

fn kind_of(kind: &str) -> Kind {
    match kind {
        "read" => Kind::Read,
        "delete" => Kind::Delete,
        // What an app does not know is no look.
        _ => Kind::Change,
    }
}

/// The tools the person may use on `c`'s computer, as it last told.
pub fn offered(shared: &Shared, c: &Contact) -> Result<Vec<Offered>> {
    let known = work::known_tools(shared, &c.device_id)?;
    let given = work::given_back(&work::requests(shared, &c.device_id)?);
    let mut out = vec![];
    let looks = if work::may_look(shared, c) { work::looks(shared, &c.device_id)? } else { None };
    for l in looks.unwrap_or_default() {
        let full = known.get(&l.op);
        let params = l.params.iter().map(|(k, h)| (k.clone(), described(h, full.and_then(|t| t.params.get(k)))));
        out.push(Offered {
            agent: DIAGNOSE_AGENT.into(),
            kind: kind_of(&l.kind),
            label: l.label.replace('{', "‹").replace('}', "›"),
            params: params.collect(),
            name: l.op,
            task: None,
            until: None,
            locked: false,
        });
    }
    if !work::may_work(shared, c)? {
        return Ok(out);
    }
    for t in work::tasks(shared, &c.device_id)?.into_iter().filter(|t| t.open()) {
        let Some(agent) = &t.agent else { continue };
        for spec in &t.ops {
            let Some(tool) = known.get(&spec.tool) else { continue };
            let plain = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_owned);
            let fixed = spec.fix.iter().map(|(k, v)| (k.clone(), plain(v))).collect();
            let op = Op { tool: tool.clone(), fixed, changed: false };
            for h in help(&[op]).ops.unwrap_or_default() {
                let params = h.params.iter().map(|(k, p)| (k.clone(), described(p, tool.params.get(k))));
                out.push(Offered {
                    agent: agent.clone(),
                    kind: tool.kind,
                    params: params.collect(),
                    label: h.label,
                    name: h.op,
                    task: Some(t.name.clone()),
                    until: t.ends_at.clone(),
                    locked: t.state == TaskState::Locked,
                });
            }
        }
    }
    out.retain(|o| !given.contains(&o.name));
    Ok(out)
}

/// Asks the contact's computer what the person may do there, if that is not known or old, and
/// waits a little for the answer.
pub async fn refresh(shared: &Shared, c: &Contact) -> Result<()> {
    let until = tokio::time::Instant::now() + ASK_WAIT;
    let mut changes = shared.inbox_seq.subscribe();
    if work::may_work(shared, c)? || work::may_look(shared, c) {
        work::ask_what_i_may(shared, c, true)?;
    }
    while work::asking(shared, &c.device_id)? {
        if tokio::time::timeout_at(until, changes.changed()).await.is_err() {
            break;
        }
    }
    Ok(())
}

/// Sends a call of an app. The contact's Klopf checks the values and answers.
pub fn call(
    shared: &Shared,
    app: &str,
    c: &Contact,
    tool: &Offered,
    values: &Map<String, Value>,
) -> Result<Result<CallSent, String>> {
    let _one = shared.apps.sending();
    if let Some(why) = super::app_files::over_limit(shared, app)? {
        return Ok(Err(why));
    }
    let to = format!("{}/{}", c.device_id, tool.agent);
    Ok(calls::send_call_by(shared, By::Agent(app), &to, &tool.name, values, None)?.map_err(|e| e.to_string()))
}

/// What came of a call of an app.
#[derive(Debug)]
pub struct Called {
    pub message: Message,
    pub tool: String,
    pub answer: Option<CallAnswer>,
    /// The person holds what this contact sends, and the answer waits for them.
    pub answer_held: bool,
}

/// The call that `m`, a message of `app`, was sent as; none for any other message.
pub fn called(shared: &Shared, app: &str, m: &Message) -> Result<Option<Called>> {
    let Some(c) = shared.store.operator_call(&m.id)?.filter(|c| c.from_agent == app) else { return Ok(None) };
    let answer = shared.store.answer_to(&c.contact, &m.id)?.and_then(|a| CallAnswer::of(&a.text));
    let answer_held = answer.is_none() && shared.store.answer_held(&c.contact, &m.id)?;
    Ok(Some(Called { message: m.clone(), tool: c.op, answer, answer_held }))
}

/// Whether an incoming message answers a call of an app. It belongs to the call, not into the
/// app's inbox. Where the person holds what the contact sends, it waits like everything else.
pub fn is_answer(shared: &Shared, device: &str, from: &str, to: &str, reply_to: Option<&str>) -> Result<bool> {
    let Some(call) = reply_to.map(|r| shared.store.operator_call(r)).transpose()?.flatten() else { return Ok(false) };
    Ok(call.contact == device
        && call.agent == from
        && call.from_agent == to
        && shared.store.is_app(to)?
        && shared.store.contact(device)?.is_some_and(|c| !c.hold_incoming))
}
