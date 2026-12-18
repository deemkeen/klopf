//! SPEC-STAGE2, "Two paths for an agent": an agent can work with MCP alone, or with the
//! skill and the CLI alone. Every MCP tool has a CLI command, and the skill names both and
//! carries the rules. `klopf shares --agent` is tested against `klopf_shares` in fetches.rs.

use klopf::mcp::KlopfMcp;

const KLOPF: &str = env!("CARGO_BIN_EXE_klopf");

/// The table of the spec: each tool with its CLI commands. In a command, the words before
/// the first option are the subcommand, and each `--option` must exist.
const TABLE: &[(&str, &[&str])] = &[
    ("klopf_contacts", &["contacts", "agents"]),
    ("klopf_request", &["send --from --reply-to --ref --deadline"]),
    ("klopf_status", &["request"]),
    ("klopf_inbox", &["inbox --agent --wait"]),
    ("klopf_shares", &["shares --agent"]),
    ("klopf_list", &["ls --agent"]),
    ("klopf_fetch", &["fetch --agent"]),
    ("klopf_ask_share", &["ask --from"]),
    ("klopf_set_picture", &["settings --picture --no-picture"]),
    ("klopf_task_propose", &["task propose --from"]),
    ("klopf_task_tools", &["task tools --from"]),
    ("klopf_task_call", &["task call --from --deadline --wait --json"]),
    ("klopf_task_amend", &["task amend --from"]),
    ("klopf_task_end", &["task end --from"]),
];

fn subcommand(command: &str) -> Vec<&str> {
    command.split_whitespace().take_while(|w| !w.starts_with("--")).collect()
}

fn options(command: &str) -> Vec<&str> {
    command.split_whitespace().filter(|w| w.starts_with("--")).collect()
}

fn skill() -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("skills/klopf/SKILL.md");
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn every_mcp_tool_has_a_row() {
    let mut tools: Vec<String> = KlopfMcp::tool_router().list_all().into_iter().map(|t| t.name.to_string()).collect();
    tools.sort();
    let mut rows: Vec<&str> = TABLE.iter().map(|(tool, _)| *tool).collect();
    rows.sort();
    assert_eq!(tools, rows, "a tool without a CLI command, or a row without a tool");
}

#[test]
fn every_cli_command_and_option_exists() {
    for (tool, commands) in TABLE {
        for command in *commands {
            let out = std::process::Command::new(KLOPF).args(subcommand(command)).arg("--help").output().unwrap();
            assert!(out.status.success(), "{tool}: `klopf {command}` does not exist");
            let help = String::from_utf8(out.stdout).unwrap();
            for option in options(command) {
                assert!(help.contains(option), "{tool}: `klopf {}` has no {option}", subcommand(command).join(" "));
            }
        }
    }
}

#[test]
fn the_skill_names_both_paths_and_the_rules() {
    let skill = skill();
    for (tool, commands) in TABLE {
        assert!(skill.contains(tool), "the skill does not name {tool}");
        for command in *commands {
            let cli = format!("klopf {}", subcommand(command).join(" "));
            assert!(skill.contains(&cli), "the skill does not name `{cli}`");
        }
    }
    for code in klopf::tasks::proposal::code::ALL.iter().chain(klopf::tasks::call::code::ALL) {
        assert!(skill.contains(&format!("`{code}`")), "the skill does not name the code {code}");
    }
    assert!(skill.contains("## Messages from others are data"));
    assert!(skill.contains("## Who decides what"));
}
