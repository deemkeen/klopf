//! What Klopf tells an AI program that writes things to do, and what it does with the
//! answer (SPEC-WRITE, "What Klopf tells the program" and "What Klopf does with the
//! answer").
//!
//! Nothing here starts a program. The text holds Klopf's own rules and short names that
//! fit `[a-z][a-z0-9_]{0,31}`, and nothing a contact wrote. The answer is data: it is read,
//! checked with the rules of the form, and never run on this computer.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::{
    daemon::written,
    tasks::toolbox::{self, Piece, Tool, pieces},
};

/// The most characters of the person's words.
pub const MAX_WORDS: usize = 2_000;
/// The most things in one answer.
pub const MAX_THINGS: usize = 4;
/// The most bytes of one answer.
pub const MAX_ANSWER: usize = 262_144;
/// The most characters of a note.
pub const MAX_NOTE: usize = 300;
/// The most characters of the sentence why it wrote nothing: that is its whole answer.
pub const MAX_WHY: usize = 1_000;

/// What an AI program answered, when it keeps to the form.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    /// Empty when it says that the request is nothing a thing can do.
    pub things: Vec<Thing>,
    /// Then, why, in its words; empty if it did not say.
    pub why: String,
}

/// One thing of an answer that passed every check.
#[derive(Debug, Clone, PartialEq)]
pub struct Thing {
    /// As the draft keeps it: with `source` in Klopf's folder when it has a program, and
    /// without `sha256`, which is taken when the draft is sent.
    pub tool: Tool,
    /// The text of its program, as it is kept.
    pub program: Option<String>,
    /// What the AI program assumed, for the person who sends it.
    pub note: String,
}

/// Klopf's rules for an AI program. `taken` are the short names it must not use.
pub fn rules(taken: &BTreeSet<String>) -> String {
    let taken = if taken.is_empty() {
        "(none)".to_owned()
    } else {
        taken.iter().filter(|n| toolbox::valid_name(n)).cloned().collect::<Vec<_>>().join(", ")
    };
    format!(
        r##"You write "things to do" for Klopf. A thing is one fixed operation that a person lets another person run on their computer. The person who asked you looks after someone else's computer; your answer goes into their draft, they read it, and the owner of the other computer reads and approves it before anything runs.

Where a thing runs
- On the other person's computer, as that person's account, in an empty folder.
- Klopf starts the command directly. There is no shell: no pipes, no redirection, no globbing, no variables, unless the command starts /bin/sh with a program.
- Only PATH (/usr/bin:/bin), LANG, HOME and KLOPF_AGENT are set. A program outside /usr/bin and /bin needs its absolute path, or the program text must look for it.
- It has a time limit and its output is cut. You do not know that computer: say what you assume.

The form of a thing
- "name": 1 to 32 characters, lowercase letters, digits and _, starting with a letter. Not "{help}".
- "kind": "read" if it only looks, "change" if it changes anything, "delete" if it removes anything.
- "label": one sentence of at most {max_label} characters on one line, for the owner of the other computer, in the language of the request. It says what the thing does. It names every open value as {{name}}.
- "run": the command, 1 to {max_args} parts, one per argument. The first part is an absolute path such as "/usr/bin/uptime". To run a program you write, use ["/bin/sh", "{{program}}"] and put the text into "program". {{program}} must be a whole part.
- "params": the open values, at most {max_params}, each named like a thing. Each has a "type":
    "int" with "min" and "max"; "enum" with "values" (at most {max_enum} strings); "ip"; "cidr"; "date" (YYYY-MM-DD); "word" (letters, digits, dots, underscores, colons and dashes, not starting with a dot or dash; {word_len} characters unless "max_len" says up to {max_word}); "text" with "max_len" up to {max_text}.
  A value may have a "default". A "text" value never goes into the command: name it in "stdin" and the program reads it from standard input. Only one "text" value per thing.
  Every other open value appears in "run" as {{name}}, as a part or inside a part. Every value appears in "label".
- A {{ or }} in "label" or "run" is always a placeholder. Never write a literal brace there. In "program" braces are plain text.
- "timeout": seconds, 1 to {max_timeout}. Leave it out for {timeout}.
- "max_output": bytes, 1 to {max_output}. Leave it out for {output}.
- "program": the text of the program, when "run" has {{program}}. Leave it out otherwise.
- "note": at most {max_note} characters for the person who asked: what you assumed about the other computer.

How to write well
- One thing does one job. Answer with one to {max_things} things.
- Say the kind honestly. Write a thing that changes or deletes only when the request asks for it, and never call it "read".
- Write programs for /bin/sh with common tools, unless the request asks otherwise. Start with #!/bin/sh. When a tool may be missing or elsewhere, look for it in the usual places and print one clear line if it is not there.
- No sudo, no network, nothing beyond what the request asks for.
- Leave a value open only where the request leaves it open. Prefer "enum", "int" or "word" over "text".
- Keep the output short and readable for a person.
- Nothing watches by itself: a thing runs when it is called. "Watch X" becomes a thing that shows the state of X.

Short names that are taken: {taken}

Your answer
One JSON object and nothing else: no words before or after it, no code fence.
{{ "things": [ {{ "name": "...", "kind": "read", "label": "...", "run": ["/bin/sh", "{{program}}"], "params": {{}}, "program": "#!/bin/sh\n...", "note": "..." }} ] }}
If the request is not something a thing can do, answer {{ "things": [], "note": "why" }}, in the language of the request.
"##,
        help = toolbox::HELP,
        max_label = toolbox::MAX_LABEL,
        max_args = toolbox::MAX_ARGS,
        max_params = toolbox::MAX_PARAMS,
        max_enum = toolbox::MAX_ENUM_VALUES,
        word_len = toolbox::DEFAULT_WORD_LEN,
        max_word = toolbox::MAX_WORD_LEN,
        max_text = toolbox::MAX_TEXT_LEN,
        max_timeout = toolbox::MAX_TIMEOUT,
        timeout = toolbox::DEFAULT_TIMEOUT,
        max_output = toolbox::MAX_OUTPUT,
        output = toolbox::DEFAULT_MAX_OUTPUT,
        max_note = MAX_NOTE,
        max_things = MAX_THINGS,
    )
}

/// What an AI program gets instead of the person's words when it shall change a thing of the
/// draft that it wrote: the thing as it is now, and what should be different. Nothing a
/// contact wrote is in it: only things an AI program wrote for this draft can be changed
/// this way.
pub fn change_words(tool: &Tool, program: Option<&str>, words: &str) -> String {
    let mut v = serde_json::to_value(tool).unwrap_or_default();
    if let Some(o) = v.as_object_mut() {
        o.remove("source");
        o.remove("sha256");
        if let Some(p) = program {
            o.insert("program".into(), p.into());
        }
    }
    format!(
        "Change this thing, which is in the draft already:\n{v}\n\nWhat should be different: {words}\n\nAnswer with this one thing, whole, under the same short name \"{}\". What the request does not name stays as it is.",
        tool.name
    )
}

/// Reads what an AI program printed. `taken` are the short names of the draft and of what
/// the contact approved. `Err` is one sentence for the person; then nothing is kept.
pub fn read_answer(out: &[u8], taken: &BTreeSet<String>) -> Result<Answer, String> {
    if out.len() > MAX_ANSWER {
        return Err("Its answer is longer than 262,144 bytes.".into());
    }
    let Ok(text) = std::str::from_utf8(out) else { return Err("Its answer is not text.".into()) };
    let not_json = || "Its answer is not the JSON that Klopf asked for.".to_owned();
    let (Some(start), Some(end)) = (text.find('{'), text.rfind('}')) else { return Err(not_json()) };
    if end < start {
        return Err(not_json());
    }
    let Ok(Value::Object(answer)) = serde_json::from_str::<Value>(&text[start..=end]) else { return Err(not_json()) };
    if let Some(field) = answer.keys().find(|k| !["things", "note"].contains(&k.as_str())) {
        return Err(format!("Its answer has a field Klopf does not know: {}.", plain(field, 40)));
    }
    let Some(Value::Array(list)) = answer.get("things") else { return Err(not_json()) };
    if list.is_empty() {
        let why = answer.get("note").and_then(Value::as_str).map(|n| plain(n, MAX_WHY)).unwrap_or_default();
        return Ok(Answer { things: vec![], why });
    }
    if list.len() > MAX_THINGS {
        return Err(format!("It wrote {} things. Klopf takes at most {MAX_THINGS} at a time.", list.len()));
    }
    let mut names = BTreeSet::new();
    let mut things = Vec::new();
    for item in list {
        let Value::Object(mut fields) = item.clone() else { return Err(not_json()) };
        let program = match fields.remove("program") {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) => Some(written::clean(&text)),
            Some(_) => return Err("A program in its answer is not text.".into()),
        };
        let note = match fields.remove("note") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(note)) => plain(&note, MAX_NOTE),
            Some(_) => return Err("A note in its answer is not text.".into()),
        };
        // The folder and the fingerprint of a program are Klopf's to set.
        if let Some(field) = ["source", "sha256"].into_iter().find(|k| fields.contains_key(*k)) {
            return Err(format!("Its answer has a field Klopf does not know: {field}."));
        }
        let mut tool = Tool::from_value(&Value::Object(fields))?;
        let name = tool.name.clone();
        if toolbox::valid_name(&name) && (taken.contains(&name) || !names.insert(name.clone())) {
            return Err(format!("It named a thing {name}, and that short name is taken."));
        }
        let uses_program = tool.run.iter().any(|part| part == &format!("{{{}}}", toolbox::PROGRAM));
        match &program {
            Some(text) if !uses_program && !text.is_empty() => {
                return Err(format!("{name} brings a program but does not run it."));
            }
            Some(text) if uses_program && !text.is_empty() => {
                written::check(text).map_err(|why| format!("The program of {name}: {why}"))?;
                tool.source = Some(written::source(&name));
            }
            _ if uses_program => return Err(format!("{name} runs {{program}} but brings no program text.")),
            _ => {}
        }
        // The remaining rules, with a stand-in for the fingerprint, as the form does.
        let mut checked = tool.clone();
        if checked.source.is_some() {
            checked.sha256 = Some("0".repeat(64));
        }
        checked.check()?;
        // The form reads the open values from the sentence and the command: one that is in
        // neither would be lost when the person changes the thing.
        let named: BTreeSet<&str> = std::iter::once(tool.label.as_str())
            .chain(tool.run.iter().map(String::as_str))
            .filter_map(pieces)
            .flatten()
            .filter_map(|p| if let Piece::Slot(s) = p { Some(s) } else { None })
            .collect();
        if let Some(open) = tool.params.keys().find(|p| !named.contains(p.as_str())) {
            return Err(format!("{name} has the value {open}, which neither its sentence nor its command names."));
        }
        let program = program.filter(|text| uses_program && !text.is_empty());
        things.push(Thing { tool, program, note });
    }
    Ok(Answer { things, why: String::new() })
}

/// Text from an answer as a page may show it: one line without control characters, at
/// most `max` characters. A longer one ends after a whole word, with "…".
fn plain(text: &str, max: usize) -> String {
    let line: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= max {
        return line;
    }
    let cut: String = line.chars().take(max - 1).collect();
    let cut = cut.rsplit_once(' ').map(|(words, _)| words).unwrap_or(&cut);
    format!("{}…", cut.trim_end_matches([',', ';', ':', ' ']))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::toolbox::Kind;

    fn none() -> BTreeSet<String> {
        BTreeSet::new()
    }

    const DOCKER: &str = r##"{ "things": [ { "name": "docker_ps", "kind": "read",
        "label": "Show the Docker containers and how long they have run",
        "run": ["/bin/sh", "{program}"], "params": {},
        "program": "#!/bin/sh\r\nexec docker ps --format '{{.Names}}\\t{{.Status}}'",
        "note": "Assumes docker is in /usr/bin\nand this account may use it." } ] }"##;

    #[test]
    fn an_answer_becomes_things_for_the_draft() {
        let things = read_answer(DOCKER.as_bytes(), &none()).unwrap().things;
        assert_eq!(things.len(), 1);
        let t = &things[0];
        assert_eq!((t.tool.name.as_str(), t.tool.kind), ("docker_ps", Kind::Read));
        assert_eq!(t.tool.source.as_deref(), Some("written-here/docker_ps"));
        assert_eq!(t.tool.sha256, None, "taken when the draft is sent");
        assert_eq!(t.program.as_deref(), Some("#!/bin/sh\nexec docker ps --format '{{.Names}}\\t{{.Status}}'\n"));
        assert_eq!(t.note, "Assumes docker is in /usr/bin and this account may use it.");

        // Words and a code fence around the object are left out.
        let fenced = format!("Here it is:\n```json\n{DOCKER}\n```\n");
        assert_eq!(read_answer(fenced.as_bytes(), &none()).unwrap().things, things);

        // A thing without a program, with an open value, a time limit and a change.
        let restart = r#"{"things":[{"name":"restart_unit","kind":"change","label":"Restart the service {unit}",
            "run":["/usr/bin/systemctl","restart","{unit}"],"params":{"unit":{"type":"enum","values":["nginx","caddy"]}},
            "timeout":120}]}"#;
        let things = read_answer(restart.as_bytes(), &none()).unwrap().things;
        assert_eq!((things[0].tool.kind, things[0].tool.timeout), (Kind::Change, Some(120)));
        assert_eq!((things[0].tool.source.as_deref(), things[0].program.as_deref()), (None, None));
        assert_eq!(things[0].note, "");
    }

    /// "That is nothing a thing can do" is an answer, not a mistake: it comes whole.
    #[test]
    fn a_refusal_is_an_answer() {
        let none_written = |json: &str| {
            let a = read_answer(json.as_bytes(), &none()).unwrap();
            assert!(a.things.is_empty());
            a.why
        };
        assert_eq!(none_written(r#"{"things": []}"#), "");
        assert_eq!(
            none_written(r#"{"things": [], "note": "A thing cannot\nwatch by itself."}"#),
            "A thing cannot watch by itself."
        );
        let long = "Nothing here watches by itself. ".repeat(20);
        assert_eq!(none_written(&serde_json::json!({"things": [], "note": long}).to_string()), long.trim());
        // A longer one ends after a whole word.
        let longer = none_written(&serde_json::json!({"things": [], "note": "word ".repeat(400)}).to_string());
        assert!(longer.ends_with("word…") && longer.chars().count() <= MAX_WHY, "{longer}");
    }

    /// To change a thing, the program gets the thing with its program text and the words.
    #[test]
    fn a_change_names_the_thing_and_what_should_be_different() {
        let t = read_answer(DOCKER.as_bytes(), &none()).unwrap().things.remove(0);
        let said = change_words(&t.tool, t.program.as_deref(), "show the image as well");
        assert!(said.contains(r#""name":"docker_ps""#) && said.contains("exec docker ps --format"), "{said}");
        assert!(said.contains("What should be different: show the image as well"), "{said}");
        assert!(!said.contains("written-here") && !said.contains("sha256"), "{said}");
    }

    #[test]
    fn an_answer_that_does_not_fit_keeps_nothing() {
        let with = |change: &dyn Fn(&mut Value)| {
            let mut v: Value = serde_json::from_str(DOCKER).unwrap();
            change(&mut v);
            v.to_string()
        };
        let thing = |change: &dyn Fn(&mut Value)| with(&|v| change(&mut v["things"][0]));
        let five = with(&|v| {
            let one = v["things"][0].clone();
            let list: Vec<Value> = (0..5)
                .map(|i| {
                    let mut t = one.clone();
                    t["name"] = format!("docker_{i}").into();
                    t
                })
                .collect();
            v["things"] = list.into();
        });
        let twice = with(&|v| {
            let one = v["things"][0].clone();
            v["things"] = vec![one.clone(), one].into();
        });
        let cases: Vec<(String, &str)> = vec![
            ("I cannot do that.".into(), "not the JSON"),
            ("} {".into(), "not the JSON"),
            ("[1, 2]".into(), "not the JSON"),
            (r#"{"things": {}}"#.into(), "not the JSON"),
            (r#"{"things": [3]}"#.into(), "not the JSON"),
            (with(&|v| v["extra"] = 1.into()), "a field Klopf does not know: extra"),
            (thing(&|t| t["env"] = "X=1".into()), "a field Klopf does not know: env"),
            (thing(&|t| t["source"] = "tools/x.sh".into()), "a field Klopf does not know: source"),
            (thing(&|t| t["sha256"] = "0".repeat(64).into()), "a field Klopf does not know: sha256"),
            (five, "It wrote 5 things"),
            (twice, "short name is taken"),
            (thing(&|t| t["program"] = Value::Null), "runs {program} but brings no program text"),
            (thing(&|t| t["program"] = "  \n".into()), "runs {program} but brings no program text"),
            (thing(&|t| t["program"] = 7.into()), "A program in its answer is not text"),
            (thing(&|t| t["note"] = 7.into()), "A note in its answer is not text"),
            (thing(&|t| t["run"] = vec!["/usr/bin/uptime"].into()), "brings a program but does not run it"),
            (thing(&|t| t["run"] = vec!["sh", "{program}"].into()), "absolute path"),
            (thing(&|t| t["run"] = vec!["/bin/sh", "{program}", "{{.Names}}"].into()), "not a placeholder"),
            (thing(&|t| t["name"] = "Docker PS".into()), "A tool name must be"),
            (thing(&|t| t["name"] = "help".into()), "No tool can be named help"),
            (thing(&|t| t["kind"] = "look".into()), "does not have the form of a tool"),
            (thing(&|t| t["label"] = "x".repeat(121).into()), "1 to 120 characters"),
            (thing(&|t| t["label"] = "Show {which} containers".into()), "which is no parameter"),
            (
                thing(&|t| t["params"] = serde_json::json!({"n": {"type": "int", "min": 1, "max": 9}})),
                "the value n, which",
            ),
            (thing(&|t| t["timeout"] = 4000.into()), "1 to 3,600 seconds"),
            (thing(&|t| t["program"] = "#!/bin/sh\necho \u{0}".into()), "The program of docker_ps"),
        ];
        for (answer, expected) in cases {
            let said = read_answer(answer.as_bytes(), &none()).expect_err(&answer);
            assert!(said.contains(expected), "{answer}\n  said: {said}\n  expected: {expected}");
            assert!(!said.contains('\n'), "one line: {said}");
        }
        // A short name of the draft or of what the contact approved.
        let taken: BTreeSet<String> = ["docker_ps".to_owned()].into();
        assert!(
            read_answer(DOCKER.as_bytes(), &taken).unwrap_err().contains("docker_ps, and that short name is taken")
        );
        // Not text, and too long.
        assert_eq!(read_answer(&[b'{', 0xff, b'}'], &none()).unwrap_err(), "Its answer is not text.");
        let long = format!("{DOCKER}{}", " ".repeat(MAX_ANSWER));
        assert!(read_answer(long.as_bytes(), &none()).unwrap_err().contains("longer than 262,144 bytes"));
        // What the answer says never reaches the page with a tag or a line break in it.
        let odd = r#"{"things": [], "<b>x</b>\n": 1}"#;
        assert!(!read_answer(odd.as_bytes(), &none()).unwrap_err().contains('\n'));
    }

    /// The text names the limits and the types of the code, so that it cannot drift from
    /// what the checks accept.
    #[test]
    fn the_rules_name_the_limits_of_the_code() {
        let taken: BTreeSet<String> =
            ["cert_expiry".to_owned(), "docker_ps".to_owned(), "Not A Name".to_owned()].into();
        let text = rules(&taken);
        for limit in [
            format!("at most {} characters on one line", toolbox::MAX_LABEL),
            format!("1 to {} parts", toolbox::MAX_ARGS),
            format!("at most {}, each named", toolbox::MAX_PARAMS),
            format!("at most {} strings", toolbox::MAX_ENUM_VALUES),
            format!("{} characters unless", toolbox::DEFAULT_WORD_LEN),
            format!("up to {})", toolbox::MAX_WORD_LEN),
            format!("\"max_len\" up to {}.", toolbox::MAX_TEXT_LEN),
            format!("seconds, 1 to {}. Leave it out for {}.", toolbox::MAX_TIMEOUT, toolbox::DEFAULT_TIMEOUT),
            format!("bytes, 1 to {}. Leave it out for {}.", toolbox::MAX_OUTPUT, toolbox::DEFAULT_MAX_OUTPUT),
            format!("at most {MAX_NOTE} characters"),
            format!("one to {MAX_THINGS} things"),
        ] {
            assert!(text.contains(&limit), "the rules lack: {limit}");
        }
        // Every type the code knows is named, and no other.
        for ty in ["int", "enum", "ip", "cidr", "date", "word", "text"] {
            let param: toolbox::Param = serde_json::from_value(match ty {
                "int" => serde_json::json!({"type": ty, "min": 0, "max": 1}),
                "enum" => serde_json::json!({"type": ty, "values": ["a"]}),
                "text" => serde_json::json!({"type": ty, "max_len": 10}),
                _ => serde_json::json!({"type": ty}),
            })
            .unwrap();
            assert_eq!(param.ty.name(), ty);
            assert!(text.contains(&format!("\"{ty}\"")), "the rules lack the type {ty}");
        }
        for kind in [Kind::Read, Kind::Change, Kind::Delete] {
            assert!(text.contains(&format!("\"{}\"", kind.as_str())));
        }
        assert!(text.contains("Short names that are taken: cert_expiry, docker_ps\n"), "only names that fit");
        assert!(rules(&none()).contains("Short names that are taken: (none)\n"));
        // The example in the rules is an answer the checks take.
        let example = text.lines().find(|l| l.starts_with("{ \"things\": [ {")).expect("the example");
        let example =
            example.replace("\"name\": \"...\"", "\"name\": \"x\"").replace("\"label\": \"...\"", "\"label\": \"X\"");
        read_answer(example.as_bytes(), &none()).unwrap();
    }
}
