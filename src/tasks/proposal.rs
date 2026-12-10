//! What the operator sends to the customer's agent `tasks`, and what comes back
//! (SPEC-TASKS, "Proposal"). Both are the text of ordinary messages: a JSON object with a
//! `kind`. The customer's Klopf answers each request with one reply.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::toolbox::{MAX_TOOLS, Tool};

/// New or changed tools, a task, or both.
pub const PROPOSE: &str = "task.propose";
/// "Read the toolbox a contact keeps for me".
pub const TOOLS: &str = "task.tools";
/// The whole new list of a task's operations, and optionally more days.
pub const AMEND: &str = "task.amend";
/// The proposer ends a task.
pub const END: &str = "task.end";
/// The longest a task may last, whatever the customer's maximum.
pub const MAX_DAYS: u32 = 365;
/// The default of the customer's maximum.
pub const DEFAULT_MAX_DAYS: u32 = 7;
pub const MAX_PURPOSE: usize = 500;
/// The customer's answer to any of these.
pub const ANSWER: &str = "task.answer";

/// Why a request to `tasks` was refused. Each has a sentence in `reason`.
pub mod code {
    /// The text is not a JSON object.
    pub const NOT_JSON: &str = "not_json";
    /// `kind` is missing or unknown.
    pub const UNKNOWN_KIND: &str = "unknown_kind";
    /// The proposal as a whole breaks a rule.
    pub const BAD_PROPOSAL: &str = "bad_proposal";
    /// A tool breaks a rule.
    pub const BAD_TOOL: &str = "bad_tool";
    /// A delivered program has the wrong hash, is too large or is no text, or the program a
    /// tool runs does not exist.
    pub const BAD_PROGRAM: &str = "bad_program";
    /// A delivered program could not be fetched from the folder the proposer shares.
    pub const NO_PROGRAM: &str = "no_program";
    /// The customer did not turn on "may propose tasks" for this contact.
    pub const NOT_ALLOWED: &str = "not_allowed";
    /// The contact is not verified with a PIN.
    pub const NOT_VERIFIED: &str = "not_verified";
    /// The customer locked everything from this contact.
    pub const LOCKED: &str = "locked";
    /// The task has ended: it takes no amendment.
    pub const ENDED: &str = "ended";
    /// Not answered within 7 days.
    pub const EXPIRED: &str = "expired";
    /// The toolbox does not fit into one answer of 16,384 bytes.
    pub const TOO_LARGE: &str = "too_large";
    pub const ALL: &[&str] = &[
        TOO_LARGE,
        NOT_JSON,
        UNKNOWN_KIND,
        BAD_PROPOSAL,
        BAD_TOOL,
        BAD_PROGRAM,
        NO_PROGRAM,
        NOT_ALLOWED,
        NOT_VERIFIED,
        LOCKED,
        ENDED,
        EXPIRED,
    ];
}

/// The states of an answer to a proposal.
pub mod state {
    pub const APPROVED: &str = "approved";
    pub const DECLINED: &str = "declined";
    pub const REFUSED: &str = "refused";
    pub const EXPIRED: &str = "expired";
    /// The answer to `task.tools`.
    pub const DONE: &str = "done";
}

/// A refusal: the code and its sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub reason: String,
}

impl Refusal {
    pub fn new(code: &'static str, reason: impl Into<String>) -> Refusal {
        Refusal { code, reason: reason.into() }
    }
}

/// A request to `tasks`, read and checked on its own, before the toolbox is looked at.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    /// Tools, a task, or both.
    Propose(ToolsProposal),
    /// A task's new list of operations; `task` is set.
    Amend(ToolsProposal),
    /// The proposer ends its task `name`.
    End(String),
    Tools,
}

/// What a proposal or an amendment holds: new or changed tools, tools to remove, and a task.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ToolsProposal {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Tool>,
    /// Names of tools to take out of the toolbox.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskPart>,
}

/// The task of a proposal or an amendment.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TaskPart {
    pub name: String,
    /// On the customer's side: the agent the task is, `<contact>-<name>`. Never sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub purpose: String,
    /// A proposal: how long the task lasts. An amendment: how many days more, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<u32>,
    pub ops: Vec<OpSpec>,
}

/// One operation of a task: a tool of the toolbox, with some parameters fixed for good.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct OpSpec {
    pub tool: String,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub fix: std::collections::BTreeMap<String, Value>,
    /// Set by the customer's Klopf when the proposal arrives, whatever the proposer sent: the
    /// parameters a call may set. A new version of the tool adds no open parameter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<Vec<String>>,
}

const PROPOSE_FIELDS: &[&str] = &["kind", "tools", "remove", "name", "purpose", "days", "ops"];
const AMEND_FIELDS: &[&str] = &["kind", "name", "days", "ops"];

/// A task's name: `[a-z0-9][a-z0-9-]{0,31}`.
pub fn valid_task_name(name: &str) -> bool {
    let b = name.as_bytes();
    (1..=32).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// Reads `name`, `purpose`, `days` and `ops`. `need_days`: a proposal must say how long.
fn task_part(obj: &serde_json::Map<String, Value>, need_days: bool) -> Result<TaskPart, Refusal> {
    let bad = |why: String| Refusal::new(code::BAD_PROPOSAL, why);
    let name = obj.get("name").and_then(Value::as_str).unwrap_or_default();
    if !valid_task_name(name) {
        return Err(bad(
            "\"name\" must be 1 to 32 lowercase letters, digits and dashes, starting with a letter or digit.".into(),
        ));
    }
    let purpose = match obj.get("purpose") {
        None => String::new(),
        Some(Value::String(s)) if s.chars().count() <= MAX_PURPOSE && !s.chars().any(char::is_control) => s.clone(),
        Some(_) => return Err(bad(format!("\"purpose\" must be one line of at most {MAX_PURPOSE} characters."))),
    };
    let days = match obj.get("days") {
        None if need_days => return Err(bad("A task needs \"days\".".into())),
        None => None,
        Some(v) => match v.as_u64() {
            Some(d) if (1..=u64::from(MAX_DAYS)).contains(&d) => Some(d as u32),
            _ => return Err(bad(format!("\"days\" must be a whole number from 1 to {MAX_DAYS}."))),
        },
    };
    let ops: Vec<OpSpec> = match obj.get("ops") {
        Some(v @ Value::Array(_)) => serde_json::from_value(v.clone())
            .map_err(|_| bad("Each operation is {\"tool\": name} with an optional \"fix\" object.".into()))?,
        _ => return Err(bad("A task needs \"ops\", a list of operations.".into())),
    };
    if ops.is_empty() || ops.len() > MAX_TOOLS {
        return Err(bad(format!("A task has 1 to {MAX_TOOLS} operations.")));
    }
    let mut seen = BTreeSet::new();
    for op in &ops {
        if !seen.insert(op.tool.as_str()) {
            return Err(bad(format!("The tool {} comes twice in \"ops\".", op.tool)));
        }
    }
    Ok(TaskPart { name: name.to_owned(), agent: None, purpose, days, ops })
}

/// Reads the text of a message to `tasks`.
pub fn parse(text: &str) -> Result<Incoming, Refusal> {
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(text) else {
        return Err(Refusal::new(code::NOT_JSON, "The message must be one JSON object."));
    };
    match obj.get("kind").and_then(Value::as_str) {
        Some(PROPOSE) => {}
        Some(TOOLS) => return Ok(Incoming::Tools),
        Some(AMEND) => {
            if let Some(k) = obj.keys().find(|k| !AMEND_FIELDS.contains(&k.as_str())) {
                return Err(Refusal::new(
                    code::BAD_PROPOSAL,
                    format!("The amendment has a field Klopf does not know: {k}."),
                ));
            }
            let task = task_part(&obj, false)?;
            return Ok(Incoming::Amend(ToolsProposal { task: Some(task), ..Default::default() }));
        }
        Some(END) => {
            let name = obj.get("name").and_then(Value::as_str).filter(|n| valid_task_name(n));
            return match name {
                Some(n) if obj.len() == 2 => Ok(Incoming::End(n.to_owned())),
                _ => Err(Refusal::new(code::BAD_PROPOSAL, "An end is {\"kind\": \"task.end\", \"name\": the task}.")),
            };
        }
        _ => {
            return Err(Refusal::new(
                code::UNKNOWN_KIND,
                format!("\"kind\" must be {PROPOSE}, {AMEND}, {END} or {TOOLS}."),
            ));
        }
    }
    if let Some(k) = obj.keys().find(|k| !PROPOSE_FIELDS.contains(&k.as_str())) {
        return Err(Refusal::new(code::BAD_PROPOSAL, format!("The proposal has a field Klopf does not know: {k}.")));
    }
    let has_task = ["name", "purpose", "days", "ops"].iter().any(|f| obj.contains_key(*f));
    let task = if has_task { Some(task_part(&obj, true)?) } else { None };
    let tools = match obj.get("tools") {
        None => Vec::new(),
        Some(Value::Array(a)) => a.clone(),
        Some(_) => return Err(Refusal::new(code::BAD_PROPOSAL, "\"tools\" must be a list.")),
    };
    if tools.len() > MAX_TOOLS {
        return Err(Refusal::new(code::BAD_PROPOSAL, format!("A proposal holds at most {MAX_TOOLS} tools.")));
    }
    let remove: Vec<String> = match obj.get("remove") {
        None => Vec::new(),
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|_| Refusal::new(code::BAD_PROPOSAL, "\"remove\" must be a list of tool names."))?,
    };
    let mut names = BTreeSet::new();
    let mut checked = Vec::new();
    for v in &tools {
        let tool = Tool::from_value(v).map_err(|e| Refusal::new(code::BAD_TOOL, e))?;
        tool.check().map_err(|e| Refusal::new(code::BAD_TOOL, e))?;
        if !names.insert(tool.name.clone()) {
            return Err(Refusal::new(code::BAD_PROPOSAL, format!("The tool {} comes twice.", tool.name)));
        }
        checked.push(tool);
    }
    for r in &remove {
        if names.contains(r) {
            return Err(Refusal::new(code::BAD_PROPOSAL, format!("The tool {r} is both proposed and removed.")));
        }
    }
    if checked.is_empty() && remove.is_empty() && task.is_none() {
        return Err(Refusal::new(code::BAD_PROPOSAL, "The proposal has no tools and no task."));
    }
    Ok(Incoming::Propose(ToolsProposal { tools: checked, remove, task }))
}

/// The text of a proposal: `{"kind": "task.propose", …}`, with the task's fields at the top.
pub fn propose_text(p: &ToolsProposal) -> String {
    wire_text(PROPOSE, p)
}

/// The text of an amendment: `{"kind": "task.amend", "name", "ops", "days"}`.
pub fn amend_text(p: &ToolsProposal) -> String {
    wire_text(AMEND, p)
}

fn wire_text(kind: &str, p: &ToolsProposal) -> String {
    let mut v = serde_json::to_value(ToolsProposal { task: None, ..p.clone() }).unwrap_or_default();
    v["kind"] = kind.into();
    if let Some(t) = &p.task
        && let Ok(Value::Object(task)) = serde_json::to_value(t)
    {
        for (k, val) in task {
            v[k] = val;
        }
    }
    v.to_string()
}

/// The answer, as the text of the reply.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Answer {
    pub kind: String,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// `task.tools`: the approved tools.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<Tool>>,
    /// An approved task or amendment: the agent to call, and when the task ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, rename = "endsAt", skip_serializing_if = "Option::is_none")]
    pub ends_at: Option<String>,
}

impl Answer {
    pub fn state(state: &str) -> Answer {
        Answer { kind: ANSWER.into(), state: state.into(), ..Default::default() }
    }

    pub fn refused(r: &Refusal) -> Answer {
        Answer { error: Some(r.code.into()), reason: Some(r.reason.clone()), ..Answer::state(state::REFUSED) }
    }

    pub fn text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Reads an answer from the text of a reply.
    pub fn of(text: &str) -> Option<Answer> {
        serde_json::from_str::<Answer>(text).ok().filter(|a| a.kind == ANSWER)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn tool() -> Value {
        json!({ "name": "web_reload", "kind": "change", "label": "Reload the web server",
            "run": ["/usr/bin/systemctl", "reload", "nginx"] })
    }

    fn refusal(v: Value) -> Refusal {
        parse(&v.to_string()).unwrap_err()
    }

    #[test]
    fn a_proposal_of_tools() {
        let Incoming::Propose(p) = parse(&json!({ "kind": PROPOSE, "tools": [tool()] }).to_string()).unwrap() else {
            panic!()
        };
        assert_eq!(p.tools[0].name, "web_reload");
        assert_eq!(parse(&propose_text(&p)).unwrap(), Incoming::Propose(p));
        assert_eq!(parse(&json!({ "kind": TOOLS }).to_string()).unwrap(), Incoming::Tools);
    }

    #[test]
    fn refusals_name_their_reason() {
        assert_eq!(parse("not json").unwrap_err().code, code::NOT_JSON);
        assert_eq!(parse("[1]").unwrap_err().code, code::NOT_JSON);
        assert_eq!(refusal(json!({ "kind": "task.run" })).code, code::UNKNOWN_KIND);
        assert_eq!(refusal(json!({ "tools": [tool()] })).code, code::UNKNOWN_KIND);
        assert_eq!(refusal(json!({ "kind": PROPOSE, "x": 1 })).code, code::BAD_PROPOSAL);
        assert_eq!(refusal(json!({ "kind": PROPOSE })).code, code::BAD_PROPOSAL);
        assert_eq!(refusal(json!({ "kind": PROPOSE, "tools": {} })).code, code::BAD_PROPOSAL);
        assert_eq!(refusal(json!({ "kind": PROPOSE, "tools": [tool(), tool()] })).code, code::BAD_PROPOSAL);
        assert_eq!(
            refusal(json!({ "kind": PROPOSE, "tools": [tool()], "remove": ["web_reload"] })).code,
            code::BAD_PROPOSAL
        );
        let mut bad = tool();
        bad["run"] = json!(["systemctl"]);
        assert_eq!(refusal(json!({ "kind": PROPOSE, "tools": [bad] })).code, code::BAD_TOOL);
        assert_eq!(refusal(json!({ "kind": PROPOSE, "tools": [tool()], "days": 3 })).code, code::BAD_PROPOSAL);
        let task = json!({ "kind": PROPOSE, "name": "proj-1", "days": 3, "ops": [{ "tool": "web_reload" }] });
        let Incoming::Propose(p) = parse(&task.to_string()).unwrap() else { panic!() };
        assert_eq!(p.task.as_ref().unwrap().days, Some(3));
        assert_eq!(parse(&propose_text(&p)).unwrap(), Incoming::Propose(p));
        let mut no_days = task.clone();
        no_days.as_object_mut().unwrap().remove("days");
        assert_eq!(refusal(no_days).code, code::BAD_PROPOSAL);
        let mut twice = task.clone();
        twice["ops"] = json!([{ "tool": "a" }, { "tool": "a" }]);
        assert_eq!(refusal(twice).code, code::BAD_PROPOSAL);
        let mut bad_name = task.clone();
        bad_name["name"] = json!("Proj 1");
        assert_eq!(refusal(bad_name).code, code::BAD_PROPOSAL);
        let amend = json!({ "kind": AMEND, "name": "proj-1", "ops": [{ "tool": "x", "fix": { "d": "a" } }] });
        let Incoming::Amend(a) = parse(&amend.to_string()).unwrap() else { panic!() };
        assert_eq!(a.task.as_ref().unwrap().days, None);
        assert_eq!(parse(&amend_text(&a)).unwrap(), Incoming::Amend(a));
        assert_eq!(refusal(json!({ "kind": AMEND, "name": "p", "ops": [], "tools": [] })).code, code::BAD_PROPOSAL);
        assert_eq!(
            parse(&json!({ "kind": END, "name": "proj-1" }).to_string()).unwrap(),
            Incoming::End("proj-1".into())
        );
        assert_eq!(refusal(json!({ "kind": END })).code, code::BAD_PROPOSAL);
        let many: Vec<Value> = (0..65).map(|_| tool()).collect();
        assert_eq!(refusal(json!({ "kind": PROPOSE, "tools": many })).code, code::BAD_PROPOSAL);
    }

    #[test]
    fn answers_read_back() {
        let a = Answer::refused(&Refusal::new(code::BAD_TOOL, "No."));
        let back = Answer::of(&a.text()).unwrap();
        assert_eq!(back.state, state::REFUSED);
        assert_eq!(back.error.as_deref(), Some(code::BAD_TOOL));
        assert_eq!(Answer::of("{\"kind\":\"other\",\"state\":\"x\"}"), None);
    }
}
