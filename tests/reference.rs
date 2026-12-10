//! Every command and option of the CLI is in `docs/reference.md` (SPEC-TASKS, "Every
//! surface"): the command as `klopf <command>`, each of its long options next to it, in the
//! same line of a code block with the comment lines under it, or in the same paragraph.

use std::process::Command;

const KLOPF: &str = env!("CARGO_BIN_EXE_klopf");

/// Options every command has, or that belong to `klopf` itself and the reference names once.
const EVERYWHERE: &[&str] = &["--help", "--version", "--data-dir", "--port"];

/// The subcommands and long options a `--help` lists.
fn help(path: &[String]) -> (Vec<String>, Vec<String>) {
    let out = Command::new(KLOPF)
        .args(path)
        .arg("--help")
        .env("KLOPF_DATA_DIR", "/nonexistent-klopf-reference-test")
        .output()
        .unwrap();
    assert!(out.status.success(), "klopf {path:?} --help");
    let text = String::from_utf8(out.stdout).unwrap();
    let (mut commands, mut options) = (Vec::new(), Vec::new());
    let mut section = "";
    for line in text.lines() {
        if !line.starts_with(' ') {
            section = line.trim_end_matches(':');
            continue;
        }
        let first = line.split_whitespace().next().unwrap_or_default();
        match section {
            "Commands" if first != "help" => commands.push(first.to_owned()),
            "Options" => {
                if let Some(long) = line.split_whitespace().find(|w| w.starts_with("--")) {
                    let long = long.trim_end_matches(',').split(['=', '<']).next().unwrap().to_owned();
                    if !EVERYWHERE.contains(&long.as_str()) {
                        options.push(long);
                    }
                }
            }
            _ => {}
        }
    }
    (commands, options)
}

/// Every command path below `path`, with its options.
fn tree(path: Vec<String>, out: &mut Vec<(Vec<String>, Vec<String>)>) {
    let (commands, options) = help(&path);
    if !path.is_empty() {
        out.push((path.clone(), options));
    }
    for c in commands {
        let mut next = path.clone();
        next.push(c);
        tree(next, out);
    }
}

/// Whether `text` names `klopf <command>` as a whole word.
fn names(text: &str, command: &str) -> bool {
    let needle = format!("klopf {command}");
    text.match_indices(&needle).any(|(i, _)| {
        text[i + needle.len()..].chars().next().is_none_or(|c| !(c.is_alphanumeric() || c == '-' || c == '_'))
    })
}

/// The places an option may stand: each code line with the comment lines under it, and each
/// paragraph of prose.
fn places(reference: &str) -> Vec<String> {
    let mut places = Vec::new();
    let mut paragraph = String::new();
    let mut code: Option<String> = None;
    for line in reference.lines() {
        let is_code = line.starts_with("    ");
        if is_code {
            if !paragraph.is_empty() {
                places.push(std::mem::take(&mut paragraph));
            }
            let continuation = line.trim_start().starts_with('#');
            match (&mut code, continuation) {
                (Some(c), true) => {
                    c.push('\n');
                    c.push_str(line);
                }
                _ => {
                    if let Some(c) = code.take() {
                        places.push(c);
                    }
                    code = Some(line.to_owned());
                }
            }
            continue;
        }
        if let Some(c) = code.take() {
            places.push(c);
        }
        if line.trim().is_empty() {
            if !paragraph.is_empty() {
                places.push(std::mem::take(&mut paragraph));
            }
        } else {
            paragraph.push('\n');
            paragraph.push_str(line);
        }
    }
    places.extend(code);
    if !paragraph.is_empty() {
        places.push(paragraph);
    }
    places
}

#[test]
fn every_command_and_option_is_in_the_reference() {
    let reference = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/reference.md")).unwrap();
    let places = places(&reference);
    let mut all = Vec::new();
    tree(Vec::new(), &mut all);
    assert!(all.len() > 40, "the tree was read: {}", all.len());
    let mut missing = Vec::new();
    for (path, options) in &all {
        let command = path.join(" ");
        let here: Vec<&String> = places.iter().filter(|p| names(p, &command)).collect();
        if here.is_empty() {
            missing.push(format!("klopf {command}"));
            continue;
        }
        for option in options {
            let found = here.iter().any(|p| {
                p.match_indices(option.as_str()).any(|(i, _)| {
                    p[i + option.len()..].chars().next().is_none_or(|c| !(c.is_alphanumeric() || c == '-'))
                })
            });
            if !found {
                missing.push(format!("klopf {command} {option}"));
            }
        }
    }
    assert!(missing.is_empty(), "missing from docs/reference.md:\n{}", missing.join("\n"));
}

/// The first bullet list after a heading or a bold lead, up to the first line that is no
/// bullet.
fn list_after(text: &str, start: &str) -> String {
    let at = text.find(start).unwrap_or_else(|| panic!("{start}"));
    let mut lines = Vec::new();
    for line in text[at..].lines().skip(1) {
        if lines.is_empty() && !line.starts_with("- ") {
            continue;
        }
        if line.starts_with("- ") || (line.starts_with("  ") && !lines.is_empty()) {
            lines.push(line);
        } else {
            break;
        }
    }
    lines.join("\n")
}

/// AGENTS.md and the skill name the same decisions as the user's (SPEC-TASKS, "Every
/// surface").
#[test]
fn agents_md_and_the_skill_name_the_same_decisions() {
    let root = env!("CARGO_MANIFEST_DIR");
    let agents = std::fs::read_to_string(format!("{root}/AGENTS.md")).unwrap();
    let skill = std::fs::read_to_string(format!("{root}/skills/klopf/SKILL.md")).unwrap();
    let a = list_after(&agents, "## What stays with your user\n");
    let s = list_after(&skill, "**Your user's:**");
    assert!(a.lines().count() >= 8, "{a}");
    assert_eq!(a, s);
}
