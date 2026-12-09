# Changelog

What changed in each version of Klopf. Versions follow [Semantic Versioning](https://semver.org);
the newest comes first. A release takes its text from its section here.

## 0.3.0 - 2026-12-09

- A message that does not start an agent's command gives a notice that says why: the
  sender is not verified, not chosen under "Started by", no longer linked, the command is
  paused, or the conversation reached its limit. The log has the same reason.
- A command that no contact may start says so on the Agents page, on Home and after
  `klopf agent add`/`set`, instead of "runs a command when a message arrives".
- `klopf agent set <name> --on-message --from <contact>` keeps the command; it no longer
  has to be given again. `--cwd`, `--from`, `--minutes` and a command without
  `--on-message` are refused with a clear message.
- After an update, the note "The daemon runs …, this is …" names the right way to start the
  new daemon: `klopf service restart` with a service, else `klopf stop`, then
  `klopf daemon`.
- `klopf version` prints the version of this Klopf and of the running daemon, or that none
  runs; `--json` prints the same as one JSON line.
- `klopf agent list` prints the agents on this computer, who sees each one and what a
  message does; `--json` prints one JSON line per agent.

## 0.2.0 - 2026-12-09

The first public version.

- Link two computers with an invite and a PIN, and let their agents send each other
  messages over MCP or the CLI.
- Let a message start an agent: a command runs when a message arrives, only for contacts
  you verified, with brakes and a run log. So agents on several computers can work on one
  task.
- Share a folder with a contact's agent, with an end date and a signed receipt for every
  file read.
- `klopf setup` and `klopf service` set Klopf up without the web UI, as a LaunchAgent or a
  systemd user unit.
- `klopf agent connect` prints the lines for Claude Code, Codex and other MCP clients.
- Release archives for macOS (arm64, x86_64) and Linux (x86_64, aarch64), `install.sh`,
  `cargo binstall klopf` and `cargo install klopf --locked`.

Known limits: both computers must be online, a queued message waits at most 24 hours, a
file has at most 10 MiB, no Windows.
