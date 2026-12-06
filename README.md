# Klopf

Two people link their computers with an invite, and their agents exchange messages.
No accounts, and neither computer is reachable from the public internet. Built on
[iroh](https://github.com/n0-computer/iroh).

Status: Stage 1 complete. All milestones M0 to M6 passed. See [SPEC.md](SPEC.md) and [CHECKS.md](CHECKS.md).

## Build

Rust 1.91 or newer.

    cargo build --release

The binary is `target/release/klopf`.

## Use

    klopf daemon             # start the daemon; prints the address of the web UI
    klopf status             # own device ID and whether others can reach this computer
    klopf invite             # create an invite: a link and a text line
    klopf link <string>      # link with an invite, or knock at an address
    klopf contacts           # contacts and pending knocks
    klopf accept <contact>   # open the door for someone who knocked; also decline, block
    klopf agent add <name> [--description <text>]   # a new agent, hidden
    klopf agent show <name> --to <contact>          # or --to-all
    klopf agent hide <name> --from <contact>        # or --from-all
    klopf send --from <agent> <contact>/<agent> <text>   # a message; --reply-to <id> to answer
    klopf inbox --agent <name> [--wait <seconds>]        # new messages as JSON lines
    klopf mcp --agent <name>                             # the MCP server, started by an agent

An agent with MCP support connects with this configuration; the Agents page shows it for
each agent, with the full path to `klopf` if it is not on your PATH:

    { "mcpServers": { "klopf": { "command": "klopf", "args": ["mcp", "--agent", "tax"] } } }

It offers four tools: `klopf_contacts`, `klopf_request`, `klopf_status` and `klopf_inbox`.
Agents without MCP use `klopf send` and `klopf inbox`.

[skills/klopf](skills/klopf/SKILL.md) is a skill that teaches an agent all of this: the
MCP tools, the CLI, linking, visibility and the errors. For Claude Code, copy the folder
to `~/.claude/skills/klopf`.

First-run setup (your name and the name of this computer) happens in the web UI.

Data lives in the platform's data directory for Klopf, for example
`~/Library/Application Support/klopf` on macOS. To run a second daemon on the same
machine, give it its own data directory and port:

    klopf --data-dir /tmp/klopf-b --port 7558 daemon
    klopf --data-dir /tmp/klopf-b --port 7558 status

`KLOPF_DATA_DIR` and `KLOPF_PORT` do the same.

Links write the device ID and the invite secret in base58, so an invite link is about 88
characters. Links in the earlier hex form still work.

Links always name port 7557, because they open on the other person's computer. When
several daemons run on one computer, the page a link opens offers the others: "Open with
Anna · Laptop". The daemons find each other through small files in
`~/Library/Caches/klopf/running` on macOS.

## Test

    cargo test

The tests start several daemons in one process. They find each other through an
in-memory address table, so they need no internet connection.

## License

MIT OR Apache-2.0
