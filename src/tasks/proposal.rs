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
    /// A part of the proposal this version of Klopf does not take yet.
    pub const NOT_SUPPORTED: &str = "not_supported";
    /// Not answered within 7 days.
    pub const EXPIRED: &str = "expired";
    pub const ALL: &[&str] = &[
        NOT_JSON,
        UNKNOWN_KIND,
        BAD_PROPOSAL,
        BAD_TOOL,
        BAD_PROGRAM,
        NO_PROGRAM,
        NOT_ALLOWED,
        NOT_VERIFIED,
        LOCKED,
        NOT_SUPPORTED,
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
    Propose(ToolsProposal),
    Tools,
}

/// The tool part of a proposal.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ToolsProposal {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Tool>,
    /// Names of tools to take out of the toolbox.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove: Vec<String>,
}

const TASK_FIELDS: &[&str] = &["name", "purpose", "days", "ops"];
const PROPOSE_FIELDS: &[&str] = &["kind", "tools", "remove", "name", "purpose", "days", "ops"];

/// Reads the text of a message to `tasks`.
pub fn parse(text: &str) -> Result<Incoming, Refusal> {
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(text) else {
        return Err(Refusal::new(code::NOT_JSON, "The message must be one JSON object."));
    };
    match obj.get("kind").and_then(Value::as_str) {
        Some(PROPOSE) => {}
        Some(TOOLS) => return Ok(Incoming::Tools),
        _ => {
            return Err(Refusal::new(code::UNKNOWN_KIND, format!("\"kind\" must be {PROPOSE} or {TOOLS}.")));
        }
    }
    if let Some(k) = obj.keys().find(|k| !PROPOSE_FIELDS.contains(&k.as_str())) {
        return Err(Refusal::new(code::BAD_PROPOSAL, format!("The proposal has a field Klopf does not know: {k}.")));
    }
    if TASK_FIELDS.iter().any(|f| obj.contains_key(*f)) {
        return Err(Refusal::new(code::NOT_SUPPORTED, "This Klopf takes tools, not tasks yet."));
    }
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
    if checked.is_empty() && remove.is_empty() {
        return Err(Refusal::new(code::BAD_PROPOSAL, "The proposal has no tools."));
    }
    Ok(Incoming::Propose(ToolsProposal { tools: checked, remove }))
}

/// The text of a proposal: `{"kind": "task.propose", …}`.
pub fn propose_text(p: &ToolsProposal) -> String {
    let mut v = serde_json::to_value(p).unwrap_or_default();
    v["kind"] = PROPOSE.into();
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
        assert_eq!(refusal(json!({ "kind": PROPOSE, "tools": [tool()], "days": 3 })).code, code::NOT_SUPPORTED);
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
