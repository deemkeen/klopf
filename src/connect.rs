//! The lines that connect an agent to this Klopf: for Claude Code, for Codex, and the JSON
//! of other MCP clients. `klopf agent add`, `klopf agent connect` and the Agents page print
//! the same. Klopf never writes into the configuration of another program.

use std::path::Path;

use crate::{DEFAULT_PORT, daemon::files};

/// The commands of one Klopf: its program, and `--data-dir` and `--port` when they differ
/// from the defaults.
pub struct Connect {
    pub program: String,
    global: Vec<String>,
}

impl Connect {
    pub fn new(data_dir: &Path, port: u16) -> Self {
        let mut global = vec![];
        if files::default_data_dir().ok().as_deref() != Some(data_dir) {
            global.push("--data-dir".to_owned());
            global.push(data_dir.display().to_string());
        }
        if port != DEFAULT_PORT {
            global.push("--port".to_owned());
            global.push(port.to_string());
        }
        Connect { program: program(), global }
    }

    /// The arguments after the program.
    pub fn args(&self, rest: &[&str]) -> Vec<String> {
        self.global.iter().cloned().chain(rest.iter().map(|s| s.to_string())).collect()
    }

    /// A command line for a POSIX shell.
    pub fn shell(&self, rest: &[&str]) -> String {
        std::iter::once(self.program.clone()).chain(self.args(rest)).map(|a| sh_quote(&a)).collect::<Vec<_>>().join(" ")
    }

    fn mcp(&self, agent: &str) -> String {
        self.shell(&["mcp", "--agent", agent])
    }

    /// Claude Code, for all projects of the user. Everything after `--` is the server.
    pub fn claude_code(&self, agent: &str) -> String {
        format!("claude mcp add --transport stdio --scope user klopf -- {}", self.mcp(agent))
    }

    /// Codex, written to `~/.codex/config.toml`.
    pub fn codex(&self, agent: &str) -> String {
        format!("codex mcp add klopf -- {}", self.mcp(agent))
    }

    /// The configuration most other MCP clients take.
    pub fn json(&self, agent: &str) -> String {
        let config = serde_json::json!({
            "mcpServers": { "klopf": { "command": self.program, "args": self.args(&["mcp", "--agent", agent]) } }
        });
        serde_json::to_string_pretty(&config).unwrap_or_default()
    }
}

/// `klopf` if that name on the PATH is this binary, else the full path of this binary.
pub fn program() -> String {
    let Ok(me) = std::env::current_exe().and_then(|p| p.canonicalize()) else {
        return "klopf".into();
    };
    let on_path = std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|dir| dir.join("klopf").canonicalize().ok().as_ref() == Some(&me))
        })
        .unwrap_or(false);
    if on_path { "klopf".into() } else { me.display().to_string() }
}

/// Quotes an argument for a POSIX shell, if it needs it. `<...>` placeholders stay bare.
pub fn sh_quote(a: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c);
    if !a.is_empty() && (a.chars().all(plain) || (a.starts_with('<') && a.ends_with('>'))) {
        a.to_owned()
    } else {
        format!("'{}'", a.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(program: &str, global: &[&str]) -> Connect {
        Connect { program: program.into(), global: global.iter().map(|s| s.to_string()).collect() }
    }

    #[test]
    fn the_three_ways_to_connect() {
        let c = at("klopf", &[]);
        assert_eq!(
            c.claude_code("tax"),
            "claude mcp add --transport stdio --scope user klopf -- klopf mcp --agent tax"
        );
        assert_eq!(c.codex("tax"), "codex mcp add klopf -- klopf mcp --agent tax");
        let v: serde_json::Value = serde_json::from_str(&c.json("tax")).unwrap();
        assert_eq!(
            v,
            serde_json::json!({ "mcpServers": { "klopf": { "command": "klopf", "args": ["mcp", "--agent", "tax"] } } })
        );
    }

    #[test]
    fn a_full_path_and_another_data_directory_are_quoted() {
        let c = at("/Users/ben/my tools/klopf", &["--data-dir", "/tmp/k b", "--port", "7560"]);
        assert_eq!(
            c.claude_code("tax"),
            "claude mcp add --transport stdio --scope user klopf -- '/Users/ben/my tools/klopf' --data-dir '/tmp/k b' \
             --port 7560 mcp --agent tax"
        );
        assert_eq!(
            c.codex("tax"),
            "codex mcp add klopf -- '/Users/ben/my tools/klopf' --data-dir '/tmp/k b' --port 7560 mcp --agent tax"
        );
        let v: serde_json::Value = serde_json::from_str(&c.json("tax")).unwrap();
        assert_eq!(v["mcpServers"]["klopf"]["command"], "/Users/ben/my tools/klopf");
        assert_eq!(v["mcpServers"]["klopf"]["args"][1], "/tmp/k b");
    }

    #[test]
    fn quoting() {
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
        assert_eq!(sh_quote("<contact>/<agent>"), "<contact>/<agent>");
        assert_eq!(sh_quote(""), "''");
    }
}
