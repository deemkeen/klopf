//! A tool and its parameters (SPEC-TASKS, "The toolbox" and "Parameter types"): the rules a
//! proposed tool must meet, the check of a value from a call, and what the customer reads.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `{program}` in `run`: the stored copy of the tool's delivered program.
pub const PROGRAM: &str = "program";
/// The operation every task and the diagnosis answer: their operations and parameters.
pub const HELP: &str = "help";
pub const MAX_LABEL: usize = 120;
pub const MAX_ARGS: usize = 32;
pub const MAX_PARAMS: usize = 16;
pub const MAX_TOOLS: usize = 64;
pub const DEFAULT_TIMEOUT: i64 = 60;
pub const MAX_TIMEOUT: i64 = 3_600;
pub const DEFAULT_MAX_OUTPUT: i64 = 16_384;
pub const MAX_OUTPUT: i64 = 262_144;
pub const DEFAULT_WORD_LEN: i64 = 64;
pub const MAX_WORD_LEN: i64 = 1_024;
/// A `text` value travels inside one message of 16,384 bytes, with the call around it.
pub const MAX_TEXT_LEN: i64 = 12_288;
pub const MAX_ENUM_VALUES: usize = 64;
pub const MAX_ENUM_VALUE_LEN: usize = 256;
/// The longest delivered program, in bytes.
pub const MAX_PROGRAM: usize = 1_048_576;

/// What a tool does, as the operator declares it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Read,
    Change,
    Delete,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Read => "read",
            Kind::Change => "change",
            Kind::Delete => "delete",
        }
    }

    /// The sign the customer sees.
    pub fn sign(self) -> &'static str {
        match self {
            Kind::Read => "🔍",
            Kind::Change => "✏️",
            Kind::Delete => "⚠️",
        }
    }
}

/// The type of a parameter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ParamType {
    Int {
        min: i64,
        max: i64,
    },
    Enum {
        values: Vec<String>,
    },
    Ip,
    Cidr,
    Date,
    Word {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_len: Option<i64>,
    },
    Text {
        max_len: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Param {
    #[serde(flatten)]
    pub ty: ParamType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
}

/// One tool of a contact's toolbox.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    pub kind: Kind,
    pub label: String,
    pub run: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, Param>,
    /// The `text` parameter that goes to standard input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output: Option<i64>,
}

const TOOL_FIELDS: &[&str] =
    &["name", "kind", "label", "run", "source", "sha256", "params", "stdin", "timeout", "max_output"];
const PARAM_FIELDS: &[&str] = &["type", "default", "min", "max", "values", "max_len"];

/// `[a-z][a-z0-9_]{0,31}`: the name of a tool or a parameter.
pub fn valid_name(name: &str) -> bool {
    let b = name.as_bytes();
    (1..=32).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

/// A part of an argument or a label: text, or a placeholder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece<'a> {
    Text(&'a str),
    Slot(&'a str),
}

/// Splits `s` into text and `{name}` placeholders. `None` for a brace that does not open or
/// close a placeholder with a valid name.
pub fn pieces(s: &str) -> Option<Vec<Piece<'_>>> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(open) = rest.find(['{', '}']) {
        if rest.as_bytes()[open] == b'}' {
            return None;
        }
        let close = open + rest[open..].find('}')?;
        let name = &rest[open + 1..close];
        if !valid_name(name) {
            return None;
        }
        if open > 0 {
            out.push(Piece::Text(&rest[..open]));
        }
        out.push(Piece::Slot(name));
        rest = &rest[close + 1..];
    }
    if !rest.is_empty() {
        out.push(Piece::Text(rest));
    }
    Some(out)
}

impl Tool {
    /// Reads a tool from JSON, refusing fields the spec does not name.
    pub fn from_value(v: &Value) -> Result<Tool, String> {
        let Some(obj) = v.as_object() else { return Err("Each tool must be a JSON object.".into()) };
        let name = obj.get("name").and_then(Value::as_str).unwrap_or("?").to_owned();
        if let Some(k) = obj.keys().find(|k| !TOOL_FIELDS.contains(&k.as_str())) {
            return Err(format!("The tool {name} has a field Klopf does not know: {k}."));
        }
        if let Some(params) = obj.get("params").and_then(Value::as_object) {
            for (p, def) in params {
                if let Some(k) = def.as_object().and_then(|o| o.keys().find(|k| !PARAM_FIELDS.contains(&k.as_str()))) {
                    return Err(format!("The parameter {p} of {name} has a field Klopf does not know: {k}."));
                }
            }
        }
        serde_json::from_value(v.clone()).map_err(|e| format!("The tool {name} does not have the form of a tool: {e}."))
    }

    pub fn timeout(&self) -> i64 {
        self.timeout.unwrap_or(DEFAULT_TIMEOUT)
    }

    pub fn max_output(&self) -> i64 {
        self.max_output.unwrap_or(DEFAULT_MAX_OUTPUT)
    }

    /// The share label and the path inside it of a delivered program.
    pub fn source_parts(&self) -> Option<(&str, &str)> {
        self.source.as_deref()?.split_once('/')
    }

    /// Every rule of SPEC-TASKS, "The toolbox", that needs no file system. The sentence of
    /// the first broken rule.
    pub fn check(&self) -> Result<(), String> {
        let n = &self.name;
        if !valid_name(n) {
            return Err(format!(
                "A tool name must be 1 to 32 characters: lowercase letters, digits and _, starting with a letter. \"{n}\" is not."
            ));
        }
        if n == HELP {
            return Err("No tool can be named help: Klopf answers help itself.".into());
        }
        // Parameters first, so that placeholders can be checked against them.
        if self.params.len() > MAX_PARAMS {
            return Err(format!("The tool {n} has more than {MAX_PARAMS} parameters."));
        }
        for (p, param) in &self.params {
            if !valid_name(p) || p == PROGRAM {
                return Err(format!(
                    "The tool {n} has a parameter named \"{p}\". Use lowercase letters, digits and _, starting with a letter, and not program."
                ));
            }
            param.ty.check().map_err(|e| format!("The parameter {p} of {n}: {e}"))?;
            if let Some(d) = &param.default {
                param.ty.accept(d).map_err(|e| format!("The default of {p} of {n} is not {e}."))?;
            }
        }
        // The label.
        let label_len = self.label.chars().count();
        if label_len == 0 || label_len > MAX_LABEL || self.label.chars().any(char::is_control) {
            return Err(format!("The label of {n} must be 1 to {MAX_LABEL} characters on one line."));
        }
        let Some(label) = pieces(&self.label) else {
            return Err(format!("The label of {n} has a {{ or }} that is not a placeholder such as {{domain}}."));
        };
        for piece in &label {
            if let Piece::Slot(s) = piece
                && !self.params.contains_key(*s)
            {
                return Err(format!("The label of {n} names {{{s}}}, which is no parameter of {n}."));
            }
        }
        // `run`.
        if self.run.is_empty() || self.run.len() > MAX_ARGS {
            return Err(format!("The tool {n} must run 1 to {MAX_ARGS} arguments."));
        }
        if self.run.iter().any(|a| a.contains('\0') || a.chars().any(char::is_control)) {
            return Err(format!("An argument of {n} has a control character."));
        }
        let program_slot = format!("{{{PROGRAM}}}");
        let first = &self.run[0];
        if first != &program_slot && !first.starts_with('/') {
            return Err(format!("The first argument of {n} must be an absolute path to a program, or {{program}}."));
        }
        if first != &program_slot && first.contains(['{', '}']) {
            return Err(format!("The first argument of {n} cannot hold a parameter."));
        }
        let mut uses_program = false;
        for arg in &self.run {
            let Some(parts) = pieces(arg) else {
                return Err(format!("An argument of {n} has a {{ or }} that is not a placeholder: {arg}"));
            };
            for piece in &parts {
                let Piece::Slot(s) = piece else { continue };
                if *s == PROGRAM {
                    if parts.len() != 1 {
                        return Err(format!("{{program}} must be a whole argument of {n}."));
                    }
                    uses_program = true;
                    continue;
                }
                match self.params.get(*s) {
                    None => return Err(format!("An argument of {n} names {{{s}}}, which is no parameter of {n}.")),
                    Some(Param { ty: ParamType::Text { .. }, .. }) => {
                        return Err(format!(
                            "The parameter {s} of {n} is text and can only go to standard input, never into an argument."
                        ));
                    }
                    Some(_) => {}
                }
            }
        }
        // A delivered program.
        match (&self.source, &self.sha256) {
            (None, None) if uses_program => {
                return Err(format!("{n} runs {{program}} but brings none: give source and sha256."));
            }
            (None, None) => {}
            (Some(_), None) | (None, Some(_)) => return Err(format!("The tool {n} needs both source and sha256.")),
            (Some(source), Some(sha)) => {
                let valid_source = source.split_once('/').is_some_and(|(label, path)| {
                    crate::proto::path::valid_segment(label) && crate::proto::path::valid_path(path)
                });
                if !valid_source {
                    return Err(format!(
                        "The source of {n} must be a path in a folder you share, such as tools/cert-renew.sh."
                    ));
                }
                if !super::valid_sha256(sha) {
                    return Err(format!("The sha256 of {n} must be 64 lowercase hex digits."));
                }
                if !uses_program {
                    return Err(format!("{n} brings a program but does not run it: put {{program}} into run."));
                }
            }
        }
        // Standard input.
        let texts: Vec<&String> =
            self.params.iter().filter(|(_, p)| matches!(p.ty, ParamType::Text { .. })).map(|(k, _)| k).collect();
        match &self.stdin {
            Some(s) if !texts.contains(&s) => {
                return Err(format!("stdin of {n} must name a parameter of type text."));
            }
            Some(_) if texts.len() > 1 => {
                return Err(format!(
                    "The tool {n} has more than one text parameter; only one can go to standard input."
                ));
            }
            None if !texts.is_empty() => {
                return Err(format!("The text parameter of {n} goes to standard input: set \"stdin\" to its name."));
            }
            _ => {}
        }
        if self.timeout.is_some_and(|t| !(1..=MAX_TIMEOUT).contains(&t)) {
            return Err(format!("The timeout of {n} must be 1 to 3,600 seconds."));
        }
        if self.max_output.is_some_and(|m| !(1..=MAX_OUTPUT).contains(&m)) {
            return Err(format!("max_output of {n} must be 1 to 262,144 bytes."));
        }
        Ok(())
    }

    /// The label with `values` put in, and the open parameters as ‹name›.
    pub fn sentence(&self, values: &BTreeMap<String, String>) -> String {
        match pieces(&self.label) {
            Some(parts) => parts
                .iter()
                .map(|p| match p {
                    Piece::Text(t) => (*t).to_owned(),
                    Piece::Slot(s) => values.get(*s).cloned().unwrap_or_else(|| format!("‹{s}›")),
                })
                .collect(),
            None => self.label.clone(),
        }
    }

    /// The arguments for one run: placeholders replaced by the checked values, `{program}` by
    /// `program`. `None` if a value is missing.
    pub fn argv(&self, program: Option<&str>, values: &BTreeMap<String, String>) -> Option<Vec<String>> {
        self.run
            .iter()
            .map(|arg| {
                let parts = pieces(arg)?;
                let mut out = String::new();
                for p in parts {
                    match p {
                        Piece::Text(t) => out.push_str(t),
                        Piece::Slot(PROGRAM) => out.push_str(program?),
                        Piece::Slot(s) => out.push_str(values.get(s)?),
                    }
                }
                Some(out)
            })
            .collect()
    }
}

impl ParamType {
    /// The rules of the type itself.
    pub fn check(&self) -> Result<(), String> {
        match self {
            ParamType::Int { min, max } if min > max => Err("min is larger than max.".into()),
            ParamType::Enum { values } => {
                if values.is_empty() || values.len() > MAX_ENUM_VALUES {
                    return Err(format!("values must hold 1 to {MAX_ENUM_VALUES} entries."));
                }
                if let Some(v) = values.iter().find(|v| !enum_value_ok(v)) {
                    return Err(format!(
                        "\"{v}\" is no valid value: use letters, digits and ._:/-, not starting with -, up to {MAX_ENUM_VALUE_LEN} characters."
                    ));
                }
                Ok(())
            }
            ParamType::Word { max_len: Some(m) } if !(1..=MAX_WORD_LEN).contains(m) => {
                Err(format!("max_len must be 1 to {MAX_WORD_LEN}."))
            }
            ParamType::Text { max_len } if !(1..=MAX_TEXT_LEN).contains(max_len) => {
                Err(format!("max_len must be 1 to {MAX_TEXT_LEN}."))
            }
            _ => Ok(()),
        }
    }

    /// Checks a value from a call and returns it in canonical form, or what was expected.
    pub fn accept(&self, v: &Value) -> Result<String, String> {
        let s = v.as_str();
        match self {
            ParamType::Int { min, max } => {
                let n = match v {
                    Value::Number(n) => n.as_i64(),
                    Value::String(s) => int_of(s),
                    _ => None,
                };
                n.filter(|n| (min..=max).contains(&n)).map(|n| n.to_string()).ok_or_else(|| self.expected())
            }
            ParamType::Enum { values } => {
                s.filter(|s| values.iter().any(|v| v == s)).map(str::to_owned).ok_or_else(|| self.expected())
            }
            ParamType::Ip => s
                .and_then(|s| s.parse::<std::net::IpAddr>().ok())
                .map(|ip| ip.to_string())
                .ok_or_else(|| self.expected()),
            ParamType::Cidr => s.and_then(cidr).ok_or_else(|| self.expected()),
            ParamType::Date => s
                .filter(|s| s.len() == 10)
                .and_then(|s| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
                .map(|d| d.format("%Y-%m-%d").to_string())
                .ok_or_else(|| self.expected()),
            ParamType::Word { max_len } => {
                let max = max_len.unwrap_or(DEFAULT_WORD_LEN) as usize;
                s.filter(|s| word_ok(s, max)).map(str::to_owned).ok_or_else(|| self.expected())
            }
            ParamType::Text { max_len } => {
                s.filter(|s| s.len() <= *max_len as usize).map(str::to_owned).ok_or_else(|| self.expected())
            }
        }
    }

    /// What a value of this type must be, for `bad_param`.
    pub fn expected(&self) -> String {
        match self {
            ParamType::Int { min, max } => format!("an integer from {min} to {max}"),
            ParamType::Enum { values } => format!("one of {}", values.join(", ")),
            ParamType::Ip => "an IP address".into(),
            ParamType::Cidr => "a network such as 10.0.0.0/24, with the host bits 0".into(),
            ParamType::Date => "a date as YYYY-MM-DD".into(),
            // Spelled out: "._:-," between two commas read as a typo.
            ParamType::Word { max_len } => format!(
                "a word of letters, digits, dots, underscores, colons and dashes, not starting \
                 with a dot or dash, up to {} characters",
                max_len.unwrap_or(DEFAULT_WORD_LEN)
            ),
            ParamType::Text { max_len } => format!("text of up to {max_len} bytes"),
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            ParamType::Int { .. } => "int",
            ParamType::Enum { .. } => "enum",
            ParamType::Ip => "ip",
            ParamType::Cidr => "cidr",
            ParamType::Date => "date",
            ParamType::Word { .. } => "word",
            ParamType::Text { .. } => "text",
        }
    }
}

fn int_of(s: &str) -> Option<i64> {
    let digits = s.strip_prefix('-').unwrap_or(s);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) || (digits.len() > 1 && digits.starts_with('0'))
    {
        return None;
    }
    s.parse().ok()
}

fn enum_value_ok(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= MAX_ENUM_VALUE_LEN
        && !v.starts_with('-')
        && v.bytes().all(|b| b.is_ascii_alphanumeric() || b".:_/-".contains(&b))
}

fn word_ok(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && !s.starts_with(['-', '.'])
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
}

/// `address/prefix` with the host bits 0, in canonical form.
fn cidr(s: &str) -> Option<String> {
    let (addr, prefix) = s.split_once('/')?;
    if prefix.is_empty() || !prefix.bytes().all(|b| b.is_ascii_digit()) || prefix.len() > 3 {
        return None;
    }
    let prefix: u32 = prefix.parse().ok()?;
    match addr.parse::<std::net::IpAddr>().ok()? {
        std::net::IpAddr::V4(_) if prefix > 32 => None,
        std::net::IpAddr::V6(_) if prefix > 128 => None,
        std::net::IpAddr::V4(a) => {
            let bits = u32::from(a);
            let mask = if prefix == 0 { 0 } else { u32::MAX.checked_shl(32 - prefix)? };
            (prefix <= 32 && bits & !mask == 0).then(|| format!("{a}/{prefix}"))
        }
        std::net::IpAddr::V6(a) => {
            let bits = u128::from(a);
            let mask = if prefix == 0 { 0 } else { u128::MAX.checked_shl(128 - prefix)? };
            (prefix <= 128 && bits & !mask == 0).then(|| format!("{a}/{prefix}"))
        }
    }
}

/// Checks a delivered program: its hash, its size and that it is UTF-8 text.
pub fn check_program(bytes: &[u8], sha256: &str) -> Result<(), String> {
    if bytes.len() > MAX_PROGRAM {
        return Err("The program is larger than 1 MiB.".into());
    }
    if super::sha256_hex(bytes) != sha256 {
        return Err("The program does not match its sha256.".into());
    }
    if std::str::from_utf8(bytes).is_err() || bytes.contains(&0) {
        return Err("The program is not UTF-8 text. Klopf runs only programs a person can read.".into());
    }
    Ok(())
}

/// The words Klopf names as a hint on the approval page, in this order, if the program has them.
pub const HINT_WORDS: &[&str] =
    &["sudo", "rm", "curl", "wget", "ssh", "nc", "chmod", "crontab", "launchctl", "systemctl"];

/// The hint words that occur in `program` as whole words.
pub fn hint_words(program: &str) -> Vec<&'static str> {
    let words: std::collections::HashSet<&str> =
        program.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).collect();
    HINT_WORDS.iter().copied().filter(|w| words.contains(w)).collect()
}

/// One line of the difference between two versions of a program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", content = "line", rename_all = "snake_case")]
pub enum DiffLine {
    Same(String),
    Removed(String),
    Added(String),
}

/// The lines that differ between `old` and `new`, with the unchanged ones between them. A
/// longest common subsequence after the common start and end; above a size where that is too
/// slow, the middle shows as removed and added whole.
pub fn diff_lines(old: &str, new: &str) -> Vec<DiffLine> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let end = a[start..].iter().rev().zip(b[start..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (ma, mb) = (&a[start..a.len() - end], &b[start..b.len() - end]);
    let mut out: Vec<DiffLine> = a[..start].iter().map(|l| DiffLine::Same((*l).to_owned())).collect();
    if ma.len().saturating_mul(mb.len()) > 4_000_000 {
        out.extend(ma.iter().map(|l| DiffLine::Removed((*l).to_owned())));
        out.extend(mb.iter().map(|l| DiffLine::Added((*l).to_owned())));
    } else {
        let (n, m) = (ma.len(), mb.len());
        let mut lcs = vec![vec![0u32; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                lcs[i][j] = if ma[i] == mb[j] { lcs[i + 1][j + 1] + 1 } else { lcs[i + 1][j].max(lcs[i][j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n || j < m {
            if i < n && j < m && ma[i] == mb[j] {
                out.push(DiffLine::Same(ma[i].to_owned()));
                i += 1;
                j += 1;
            } else if j < m && (i == n || lcs[i][j + 1] > lcs[i + 1][j]) {
                out.push(DiffLine::Added(mb[j].to_owned()));
                j += 1;
            } else {
                out.push(DiffLine::Removed(ma[i].to_owned()));
                i += 1;
            }
        }
    }
    out.extend(a[a.len() - end..].iter().map(|l| DiffLine::Same((*l).to_owned())));
    out
}

/// How many lines changed: the larger of removed and added lines.
pub fn changed_lines(diff: &[DiffLine]) -> usize {
    let removed = diff.iter().filter(|d| matches!(d, DiffLine::Removed(_))).count();
    let added = diff.iter().filter(|d| matches!(d, DiffLine::Added(_))).count();
    removed.max(added)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const SHA: &str = "9f2c000000000000000000000000000000000000000000000000000000000000";

    fn tool(v: Value) -> Result<(), String> {
        Tool::from_value(&v)?.check()
    }

    fn cert_expiry() -> Value {
        json!({ "name": "cert_expiry", "kind": "read",
            "label": "Read when the certificate of {domain} expires",
            "source": "tools/cert-expiry.sh", "sha256": SHA,
            "run": ["/bin/sh", "{program}", "{domain}"],
            "params": { "domain": { "type": "enum", "values": ["shop.example", "api.example"] } } })
    }

    fn with(mut v: Value, key: &str, value: Value) -> Value {
        v[key] = value;
        v
    }

    fn err(v: Value) -> String {
        tool(v).unwrap_err()
    }

    #[test]
    fn the_examples_of_the_spec_pass() {
        tool(cert_expiry()).unwrap();
        tool(json!({ "name": "cert_renew", "kind": "change", "label": "Renew the certificate of {domain}",
            "source": "tools/cert-renew.sh", "sha256": SHA, "run": ["/bin/sh", "{program}", "{domain}"],
            "params": { "domain": { "type": "enum", "values": ["shop.example"] } }, "timeout": 300 }))
        .unwrap();
        tool(json!({ "name": "web_reload", "kind": "change", "label": "Reload the web server",
            "run": ["/usr/bin/systemctl", "reload", "nginx"] }))
        .unwrap();
    }

    #[test]
    fn names() {
        assert!(err(with(cert_expiry(), "name", json!("Cert"))).contains("A tool name"));
        assert!(err(with(cert_expiry(), "name", json!("1cert"))).contains("A tool name"));
        assert!(err(with(cert_expiry(), "name", json!("cert-expiry"))).contains("A tool name"));
        assert!(err(with(cert_expiry(), "name", json!("a".repeat(33)))).contains("A tool name"));
        tool(with(cert_expiry(), "name", json!("a".repeat(32)))).unwrap();
        assert!(err(with(cert_expiry(), "name", json!("help"))).contains("help"));
    }

    #[test]
    fn unknown_fields_and_kinds() {
        assert!(err(with(cert_expiry(), "shell", json!(true))).contains("does not know: shell"));
        assert!(err(with(cert_expiry(), "kind", json!("write"))).contains("form of a tool"));
        let mut v = cert_expiry();
        v["params"]["domain"]["regex"] = json!(".*");
        assert!(err(v).contains("does not know: regex"));
        assert!(err(json!([1])).contains("JSON object"));
    }

    #[test]
    fn labels() {
        assert!(err(with(cert_expiry(), "label", json!(""))).contains("1 to 120"));
        assert!(err(with(cert_expiry(), "label", json!("x".repeat(121)))).contains("1 to 120"));
        assert!(err(with(cert_expiry(), "label", json!("two\nlines"))).contains("one line"));
        assert!(err(with(cert_expiry(), "label", json!("Read {host}"))).contains("no parameter"));
        assert!(err(with(cert_expiry(), "label", json!("Read {domain"))).contains("not a placeholder"));
        assert!(err(with(cert_expiry(), "label", json!("Read } of {domain}"))).contains("not a placeholder"));
    }

    #[test]
    fn run() {
        assert!(err(with(cert_expiry(), "run", json!([]))).contains("1 to 32"));
        assert!(err(with(cert_expiry(), "run", json!(vec!["/bin/true"; 33]))).contains("1 to 32"));
        assert!(err(with(cert_expiry(), "run", json!(["sh", "{program}"]))).contains("absolute path"));
        assert!(err(with(cert_expiry(), "run", json!(["/bin/{domain}", "{program}"]))).contains("cannot hold"));
        assert!(err(with(cert_expiry(), "run", json!(["/bin/sh", "x{program}"]))).contains("whole argument"));
        assert!(err(with(cert_expiry(), "run", json!(["/bin/sh", "{program}", "{host}"]))).contains("no parameter"));
        assert!(err(with(cert_expiry(), "run", json!(["/bin/sh", "{program}", "a\u{1}"]))).contains("control"));
        // A parameter with text around it, and {program} first.
        tool(with(cert_expiry(), "run", json!(["{program}", "--domain={domain}"]))).unwrap();
        // {program} only with a delivered program, and a delivered program must run.
        let mut v = with(cert_expiry(), "source", Value::Null);
        v.as_object_mut().unwrap().remove("source");
        v.as_object_mut().unwrap().remove("sha256");
        assert!(err(v).contains("brings none"));
        assert!(err(with(cert_expiry(), "run", json!(["/bin/echo", "{domain}"]))).contains("does not run it"));
    }

    #[test]
    fn delivered_programs() {
        let mut v = cert_expiry();
        v.as_object_mut().unwrap().remove("sha256");
        assert!(err(v).contains("both source and sha256"));
        assert!(err(with(cert_expiry(), "sha256", json!("9F2C"))).contains("64 lowercase hex"));
        assert!(err(with(cert_expiry(), "source", json!("cert.sh"))).contains("folder you share"));
        assert!(err(with(cert_expiry(), "source", json!("tools/../x.sh"))).contains("folder you share"));
        assert!(err(with(cert_expiry(), "source", json!("tools/.hidden.sh"))).contains("folder you share"));
    }

    #[test]
    fn limits() {
        assert!(err(with(cert_expiry(), "timeout", json!(0))).contains("timeout"));
        assert!(err(with(cert_expiry(), "timeout", json!(3601))).contains("timeout"));
        tool(with(cert_expiry(), "timeout", json!(3600))).unwrap();
        assert!(err(with(cert_expiry(), "max_output", json!(262_145))).contains("max_output"));
        assert!(err(with(cert_expiry(), "max_output", json!(0))).contains("max_output"));
        let params: serde_json::Map<String, Value> =
            (0..17).map(|i| (format!("p{i}"), json!({ "type": "ip" }))).collect();
        assert!(err(with(cert_expiry(), "params", Value::Object(params))).contains("more than 16"));
        assert!(err(with(cert_expiry(), "params", json!({ "program": { "type": "ip" } }))).contains("not program"));
    }

    #[test]
    fn text_goes_only_to_standard_input() {
        let base = json!({ "name": "note", "kind": "change", "label": "Write a note",
            "run": ["/usr/bin/tee", "/tmp/note"], "params": { "body": { "type": "text", "max_len": 100 } } });
        assert!(err(base.clone()).contains("set \"stdin\""));
        tool(with(base.clone(), "stdin", json!("body"))).unwrap();
        assert!(err(with(base.clone(), "stdin", json!("other"))).contains("type text"));
        let in_arg = with(with(base.clone(), "stdin", json!("body")), "run", json!(["/bin/echo", "{body}"]));
        assert!(err(in_arg).contains("standard input"));
        let mut no_len = with(base, "stdin", json!("body"));
        no_len["params"]["body"] = json!({ "type": "text" });
        assert!(err(no_len).contains("form of a tool"));
    }

    #[test]
    fn types_and_their_rules() {
        let p = |ty: Value| tool(with(cert_expiry(), "params", json!({ "domain": ty })));
        assert!(p(json!({ "type": "int", "min": 5, "max": 1 })).unwrap_err().contains("min is larger"));
        assert!(p(json!({ "type": "int", "min": 1 })).unwrap_err().contains("form of a tool"));
        assert!(p(json!({ "type": "enum", "values": [] })).unwrap_err().contains("1 to 64"));
        assert!(p(json!({ "type": "enum", "values": ["-rf"] })).unwrap_err().contains("not starting with -"));
        assert!(p(json!({ "type": "enum", "values": ["a b"] })).unwrap_err().contains("no valid value"));
        assert!(p(json!({ "type": "word", "max_len": 0 })).unwrap_err().contains("max_len"));
        assert!(p(json!({ "type": "text", "max_len": 65_537 })).unwrap_err().contains("max_len"));
        assert!(p(json!({ "type": "regex" })).unwrap_err().contains("form of a tool"));
        assert!(p(json!({ "type": "ip", "default": "nope" })).unwrap_err().contains("default"));
        p(json!({ "type": "ip", "default": "10.0.0.1" })).unwrap();
        for ok in
            [json!({ "type": "ip" }), json!({ "type": "cidr" }), json!({ "type": "date" }), json!({ "type": "word" })]
        {
            p(ok).unwrap();
        }
    }

    #[test]
    fn values_are_checked_and_canonical() {
        let int = ParamType::Int { min: 1, max: 10 };
        assert_eq!(int.accept(&json!(5)).unwrap(), "5");
        assert_eq!(int.accept(&json!("7")).unwrap(), "7");
        assert!(int.accept(&json!(11)).is_err());
        assert!(int.accept(&json!("07")).is_err());
        assert!(int.accept(&json!("5; rm")).is_err());
        assert!(int.accept(&json!(1.5)).is_err());
        let e = ParamType::Enum { values: vec!["shop.example".into()] };
        assert_eq!(e.accept(&json!("shop.example")).unwrap(), "shop.example");
        assert_eq!(e.accept(&json!("evil.example")).unwrap_err(), "one of shop.example");
        assert_eq!(ParamType::Ip.accept(&json!("10.0.0.1")).unwrap(), "10.0.0.1");
        assert_eq!(ParamType::Ip.accept(&json!("2001:DB8::1")).unwrap(), "2001:db8::1");
        assert!(ParamType::Ip.accept(&json!("10.0.0.256")).is_err());
        assert!(ParamType::Ip.accept(&json!("-1")).is_err());
        assert_eq!(ParamType::Cidr.accept(&json!("10.0.0.0/24")).unwrap(), "10.0.0.0/24");
        assert_eq!(ParamType::Cidr.accept(&json!("0.0.0.0/0")).unwrap(), "0.0.0.0/0");
        assert_eq!(ParamType::Cidr.accept(&json!("2001:DB8::/32")).unwrap(), "2001:db8::/32");
        assert!(ParamType::Cidr.accept(&json!("10.0.0.5/24")).is_err(), "host bits");
        assert!(ParamType::Cidr.accept(&json!("10.0.0.0/33")).is_err());
        assert!(ParamType::Cidr.accept(&json!("10.0.0.0")).is_err());
        assert_eq!(ParamType::Date.accept(&json!("2027-01-06")).unwrap(), "2027-01-06");
        assert!(ParamType::Date.accept(&json!("2027-02-30")).is_err());
        assert!(ParamType::Date.accept(&json!("2027-1-6")).is_err());
        let w = ParamType::Word { max_len: None };
        assert_eq!(w.accept(&json!("nginx-1.2:x_y")).unwrap(), "nginx-1.2:x_y");
        for bad in ["-rf", ".hidden", "a b", "a/b", "a;b", "", "ä"] {
            assert!(w.accept(&json!(bad)).is_err(), "{bad}");
        }
        assert!(w.accept(&json!("a".repeat(65))).is_err());
        assert!(ParamType::Word { max_len: Some(3) }.accept(&json!("abcd")).is_err());
        let t = ParamType::Text { max_len: 5 };
        assert_eq!(t.accept(&json!("a; b")).unwrap(), "a; b");
        assert!(t.accept(&json!("abcdef")).is_err());
        assert!(t.accept(&json!(5)).is_err());
    }

    #[test]
    fn sentences_and_arguments() {
        let t = Tool::from_value(&cert_expiry()).unwrap();
        let mut values = BTreeMap::new();
        assert_eq!(t.sentence(&values), "Read when the certificate of ‹domain› expires");
        values.insert("domain".to_owned(), "shop.example".to_owned());
        assert_eq!(t.sentence(&values), "Read when the certificate of shop.example expires");
        assert_eq!(t.argv(Some("/data/tools/abc"), &values).unwrap(), ["/bin/sh", "/data/tools/abc", "shop.example"]);
        assert_eq!(t.argv(None, &values), None);
        assert_eq!(t.argv(Some("/p"), &BTreeMap::new()), None);
    }

    #[test]
    fn programs_are_checked() {
        let text = b"#!/bin/sh\necho hi\n";
        let sha = crate::tasks::sha256_hex(text);
        check_program(text, &sha).unwrap();
        assert!(check_program(text, SHA).unwrap_err().contains("sha256"));
        let binary = [0x7fu8, b'E', b'L', b'F', 0, 1];
        assert!(check_program(&binary, &crate::tasks::sha256_hex(&binary)).unwrap_err().contains("UTF-8"));
        let big = vec![b'a'; MAX_PROGRAM + 1];
        assert!(check_program(&big, &crate::tasks::sha256_hex(&big)).unwrap_err().contains("1 MiB"));
    }

    #[test]
    fn hints_and_differences() {
        assert_eq!(hint_words("#!/bin/sh\nsudo rm -rf /tmp/x\ncurl https://a\nformat\n"), ["sudo", "rm", "curl"]);
        assert!(hint_words("confirm the transform").is_empty(), "whole words only");
        let old = "a\nb\nc\nd\n";
        let new = "a\nB\nc\nd\ne\n";
        let diff = diff_lines(old, new);
        assert_eq!(
            diff,
            [
                DiffLine::Same("a".into()),
                DiffLine::Removed("b".into()),
                DiffLine::Added("B".into()),
                DiffLine::Same("c".into()),
                DiffLine::Same("d".into()),
                DiffLine::Added("e".into()),
            ]
        );
        assert_eq!(changed_lines(&diff), 2);
        assert_eq!(changed_lines(&diff_lines(old, old)), 0);
        assert_eq!(changed_lines(&diff_lines("", "x\ny\n")), 2);
    }
}
