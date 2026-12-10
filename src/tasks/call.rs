//! A call and its answer (SPEC-TASKS, "A call and its answer"): what the dispatcher sends to
//! a task or to `diagnose`, the check of its values against an operation, and every answer.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::toolbox::{HELP, ParamType, Tool};

/// The error codes of an answer.
pub mod code {
    pub const NOT_JSON: &str = "not_json";
    pub const UNKNOWN_OP: &str = "unknown_op";
    pub const BAD_PARAM: &str = "bad_param";
    pub const REFUSED_BY_CUSTOMER: &str = "refused_by_customer";
    pub const LOCKED: &str = "locked";
    pub const ENDED: &str = "ended";
    pub const TOOL_CHANGED: &str = "tool_changed";
    pub const EXPIRED: &str = "expired";
    pub const RATE_LIMITED: &str = "rate_limited";
    pub const FAILED: &str = "failed";
    pub const INTERRUPTED: &str = "interrupted";
    pub const TIMEOUT: &str = "timeout";
    pub const ALL: &[&str] = &[
        NOT_JSON,
        UNKNOWN_OP,
        BAD_PARAM,
        REFUSED_BY_CUSTOMER,
        LOCKED,
        ENDED,
        TOOL_CHANGED,
        EXPIRED,
        RATE_LIMITED,
        FAILED,
        INTERRUPTED,
        TIMEOUT,
    ];
}

/// An operation a task or the diagnosis offers: an approved tool, with the values the task
/// fixed for good, in canonical form.
#[derive(Debug, Clone, PartialEq)]
pub struct Op {
    pub tool: Tool,
    pub fixed: BTreeMap<String, String>,
}

impl Op {
    pub fn name(&self) -> &str {
        &self.tool.name
    }

    /// The parameters a call may set.
    pub fn open(&self) -> impl Iterator<Item = (&String, &super::toolbox::Param)> {
        self.tool.params.iter().filter(|(k, _)| !self.fixed.contains_key(*k))
    }

    /// The label with the fixed values put in, and ‹name› for the open ones.
    pub fn sentence(&self) -> String {
        self.tool.sentence(&self.fixed)
    }
}

/// One open parameter, as `help` describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParamHelp {
    #[serde(rename = "type")]
    pub ty: String,
    /// What a value must be.
    pub expected: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
}

/// One operation, as `help` describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpHelp {
    pub op: String,
    pub kind: String,
    pub label: String,
    pub params: BTreeMap<String, ParamHelp>,
}

/// The answer to a call.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CallAnswer {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i32>,
    /// `bad_param`: which parameter, and what it must be.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    /// `help`: the operations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ops: Option<Vec<OpHelp>>,
}

impl CallAnswer {
    pub fn refused(error: &str) -> CallAnswer {
        CallAnswer { ok: false, error: Some(error.into()), ..Default::default() }
    }

    /// A refusal or an end that names the operation.
    pub fn of_op(op: &str, error: &str) -> CallAnswer {
        CallAnswer { op: Some(op.into()), ..CallAnswer::refused(error) }
    }

    pub fn bad_param(op: &str, param: &str, expected: impl Into<String>) -> CallAnswer {
        CallAnswer {
            param: Some(param.into()),
            expected: Some(expected.into()),
            ..CallAnswer::of_op(op, code::BAD_PARAM)
        }
    }

    pub fn ran(op: &str, exit: Option<i32>, output: String, truncated: bool) -> CallAnswer {
        if exit == Some(0) {
            CallAnswer {
                ok: true,
                op: Some(op.into()),
                output: Some(output),
                truncated: Some(truncated),
                ..Default::default()
            }
        } else {
            CallAnswer { exit, output: Some(output), truncated: Some(truncated), ..CallAnswer::of_op(op, code::FAILED) }
        }
    }

    pub fn text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn of(text: &str) -> Option<CallAnswer> {
        serde_json::from_str(text).ok()
    }
}

/// A call as it arrived: the operation and the values given.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub op: String,
    pub args: Map<String, Value>,
}

/// Reads the text of a call: one JSON object with `op` and the values.
pub fn parse(text: &str) -> Result<Call, Box<CallAnswer>> {
    let Ok(Value::Object(mut obj)) = serde_json::from_str::<Value>(text) else {
        return Err(Box::new(CallAnswer::refused(code::NOT_JSON)));
    };
    let op = match obj.remove("op") {
        Some(Value::String(op)) => op,
        _ => return Err(Box::new(CallAnswer::refused(code::UNKNOWN_OP))),
    };
    Ok(Call { op, args: obj })
}

/// Finds the operation and checks every value. Returns the operation and all values in
/// canonical form, the fixed ones and the defaults included.
pub fn check<'a>(ops: &'a [Op], call: &Call) -> Result<(&'a Op, BTreeMap<String, String>), Box<CallAnswer>> {
    let Some(op) = ops.iter().find(|o| o.name() == call.op) else {
        return Err(Box::new(CallAnswer::of_op(&call.op, code::UNKNOWN_OP)));
    };
    let name = op.name();
    let mut values = op.fixed.clone();
    for (key, value) in &call.args {
        if op.fixed.contains_key(key) {
            return Err(Box::new(CallAnswer::bad_param(name, key, "nothing: the task fixed this value")));
        }
        let Some(param) = op.tool.params.get(key) else {
            return Err(Box::new(CallAnswer::bad_param(name, key, "nothing: no such parameter")));
        };
        let canonical = param.ty.accept(value).map_err(|e| Box::new(CallAnswer::bad_param(name, key, e)))?;
        values.insert(key.clone(), canonical);
    }
    for (key, param) in op.open() {
        if values.contains_key(key) {
            continue;
        }
        match &param.default {
            Some(d) => {
                let canonical = param.ty.accept(d).map_err(|e| Box::new(CallAnswer::bad_param(name, key, e)))?;
                values.insert(key.clone(), canonical);
            }
            None => return Err(Box::new(CallAnswer::bad_param(name, key, param.ty.expected()))),
        }
    }
    Ok((op, values))
}

/// The answer to `{"op": "help"}`.
pub fn help(ops: &[Op]) -> CallAnswer {
    let ops = ops
        .iter()
        .map(|o| OpHelp {
            op: o.name().to_owned(),
            kind: o.tool.kind.as_str().to_owned(),
            label: o.sentence(),
            params: o
                .open()
                .map(|(k, p)| {
                    (
                        k.clone(),
                        ParamHelp { ty: p.ty.name().into(), expected: p.ty.expected(), default: p.default.clone() },
                    )
                })
                .collect(),
        })
        .collect();
    CallAnswer { ok: true, op: Some(HELP.into()), ops: Some(ops), ..Default::default() }
}

/// The value that goes to standard input, if the tool names one.
pub fn stdin_of<'a>(tool: &Tool, values: &'a BTreeMap<String, String>) -> Option<&'a str> {
    let name = tool.stdin.as_ref()?;
    matches!(tool.params.get(name).map(|p| &p.ty), Some(ParamType::Text { .. }))
        .then(|| values.get(name).map(String::as_str))
        .flatten()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn op(fixed: &[(&str, &str)]) -> Op {
        let tool = Tool::from_value(&json!({ "name": "cert_renew", "kind": "change",
            "label": "Renew the certificate of {domain} for {days} days",
            "run": ["/usr/bin/renew", "{domain}", "--days={days}"],
            "params": { "domain": { "type": "enum", "values": ["shop.example", "api.example"] },
                        "days": { "type": "int", "min": 1, "max": 90, "default": 30 } } }))
        .unwrap();
        tool.check().unwrap();
        Op { tool, fixed: fixed.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect() }
    }

    fn call(text: Value) -> Result<BTreeMap<String, String>, Box<CallAnswer>> {
        let ops = [op(&[("domain", "shop.example")])];
        check(&ops, &parse(&text.to_string())?).map(|(_, v)| v)
    }

    #[test]
    fn values_are_checked_fixed_and_defaulted() {
        let v = call(json!({ "op": "cert_renew" })).unwrap();
        assert_eq!(v["domain"], "shop.example");
        assert_eq!(v["days"], "30", "the default");
        assert_eq!(call(json!({ "op": "cert_renew", "days": "7" })).unwrap()["days"], "7");
    }

    #[test]
    fn every_refusal_has_its_code() {
        assert_eq!(parse("nope").unwrap_err().error.as_deref(), Some(code::NOT_JSON));
        assert_eq!(parse("{}").unwrap_err().error.as_deref(), Some(code::UNKNOWN_OP));
        let e = call(json!({ "op": "rm" })).unwrap_err();
        assert_eq!((e.error.as_deref(), e.op.as_deref()), (Some(code::UNKNOWN_OP), Some("rm")));
        let e = call(json!({ "op": "cert_renew", "domain": "api.example" })).unwrap_err();
        assert_eq!((e.error.as_deref(), e.param.as_deref()), (Some(code::BAD_PARAM), Some("domain")));
        assert!(e.expected.unwrap().contains("fixed"));
        let e = call(json!({ "op": "cert_renew", "shell": "x" })).unwrap_err();
        assert_eq!(e.param.as_deref(), Some("shell"));
        let e = call(json!({ "op": "cert_renew", "days": "7; rm -rf /" })).unwrap_err();
        assert_eq!(e.expected.as_deref(), Some("an integer from 1 to 90"));
        let mut no_default = op(&[]);
        no_default.tool.params.get_mut("days").unwrap().default = None;
        let e = check(&[no_default], &parse(r#"{"op":"cert_renew","domain":"shop.example"}"#).unwrap()).unwrap_err();
        assert_eq!((e.param.as_deref(), e.expected.as_deref()), (Some("days"), Some("an integer from 1 to 90")));
    }

    #[test]
    fn help_names_only_open_parameters() {
        let a = help(&[op(&[("domain", "shop.example")])]);
        let ops = a.ops.unwrap();
        assert_eq!(ops[0].label, "Renew the certificate of shop.example for ‹days› days");
        assert_eq!(ops[0].params.keys().collect::<Vec<_>>(), ["days"]);
        assert_eq!(ops[0].params["days"].default, Some(json!(30)));
    }

    #[test]
    fn answers_have_the_spec_form() {
        assert_eq!(
            serde_json::to_value(CallAnswer::ran("x", Some(0), "hi".into(), false)).unwrap(),
            json!({ "ok": true, "op": "x", "output": "hi", "truncated": false })
        );
        assert_eq!(
            serde_json::to_value(CallAnswer::ran("x", Some(2), "".into(), false)).unwrap(),
            json!({ "ok": false, "op": "x", "error": "failed", "exit": 2, "output": "", "truncated": false })
        );
        assert_eq!(
            serde_json::to_value(CallAnswer::of_op("x", code::TIMEOUT)).unwrap(),
            json!({ "ok": false, "op": "x", "error": "timeout" })
        );
        let a = CallAnswer::bad_param("x", "d", "a date as YYYY-MM-DD");
        assert_eq!(CallAnswer::of(&a.text()), Some(a));
    }
}
