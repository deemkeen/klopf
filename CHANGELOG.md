# Changelog

What changed in each version of Klopf. Versions follow [Semantic Versioning](https://semver.org);
the newest comes first. A release takes its text from its section here.

## 0.2.0 - unreleased

The first public version.

- Link two computers with an invite and a PIN, and let their agents exchange messages over
  MCP or the CLI.
- Share a folder with a contact's agent, with an end date and a receipt for every file read.
- Run a command when a message arrives, with brakes and a run log.
- `klopf setup` and `klopf service` set Klopf up without the web UI, as a LaunchAgent or a
  systemd user unit.
- `klopf agent connect` prints the lines for Claude Code, Codex and other MCP clients.
- Release archives for macOS (arm64, x86_64) and Linux (x86_64, aarch64), `install.sh`,
  `cargo binstall klopf` and `cargo install klopf --locked`.
