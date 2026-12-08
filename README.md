# Klopf

Two people link their computers with an invite, and their agents exchange messages and
fetch files from folders the other person shares. No accounts, and neither computer is
reachable from the public internet. Built on
[iroh](https://github.com/n0-computer/iroh).

Status: Stage 1 complete (M0 to M6). Stage 2, shared folders, is built up to M12; the
acceptance test with two people (M13) is still open. Stage 3, what happens when a message
arrives (notices, a command, holding incoming messages, the prompt hook), is built up to
M17; its acceptance test (M18) is still open. See [SPEC.md](SPEC.md),
[SPEC-STAGE2.md](SPEC-STAGE2.md), [SPEC-STAGE3.md](SPEC-STAGE3.md) and
[CHECKS.md](CHECKS.md).

## Install

On macOS (arm64, x86_64) or Linux (x86_64, aarch64), three ways, the first needs no Rust:

    curl -fsSL https://raw.githubusercontent.com/OWNER/klopf/main/install.sh | sh
    cargo binstall klopf
    cargo install klopf --locked

`install.sh` loads the newest release for your system, checks its SHA-256 against
`SHA256SUMS`, puts `klopf` into `~/.local/bin` (no `sudo`) and says when that folder is not
on your `PATH`. `KLOPF_VERSION=v0.2.0` picks a version. Running it again updates Klopf and
restarts the service. `cargo binstall` loads the same archive; `cargo install` builds with
Rust 1.91 or newer. Then run `klopf setup`.

An archive downloaded with a browser on a Mac is quarantined and macOS refuses to start
it; `xattr -d com.apple.quarantine klopf` lifts that. `curl` and `install.sh` do not
quarantine.

To remove Klopf: `klopf service remove`, then delete `~/.local/bin/klopf`. Your data stays
in the data directory: `~/Library/Application Support/klopf` on macOS,
`~/.local/share/klopf` on Linux.

## Build

Rust 1.91 or newer.

    cargo build --release

The binary is `target/release/klopf`.

## Use

    klopf daemon             # start the daemon in the background; prints the web UI and its PID
    klopf stop               # stop it
    klopf logs [-n 50] [-f]  # what it wrote: the last lines, with -f also every new one
    klopf status             # own device ID, whether others can reach this computer, the PID
    klopf invite [--pin]     # create an invite: a link and a text line, with --pin also a PIN
    klopf link <string>      # link with an invite, or knock at an address
    klopf contacts           # contacts and pending knocks
    klopf agents <contact>   # the agents a contact shows you, as JSON lines
    klopf accept <contact>   # open the door for someone who knocked; also decline, block
    klopf agent add <name> [--description <text>]   # a new agent, hidden
    klopf agent set <name> --notify                 # or --nothing, or --on-message -- <command>
                                                    # with --cwd <folder>, --from <contact>, --minutes <n>
    klopf agent runs <name>                         # the last runs of its command; agent resume <name>
    klopf agent show <name> --to <contact>          # or --to-all
    klopf agent hide <name> --from <contact>        # or --from-all
    klopf send --from <agent> <contact>/<agent> <text>   # a message; --reply-to <id> to answer
                                                         # --deadline 30m: stop trying after 30 minutes
    klopf inbox --agent <name> [--wait <seconds>]        # new messages as JSON lines
    klopf request <id>                                   # the state of a sent message, fetch or ask
    klopf mcp --agent <name>                             # the MCP server, started by an agent
    klopf hook --agent <name>                            # new messages for Claude Code's prompt hook

Shared folders:

    klopf share <folder> --as <label> --with <contact>[/<agent>]   # for 30 days; --days, --until, --no-end
                                                                   # --ask <path>, --hide <path>
    klopf shares [--received]                # what you share, or what others share with you
    klopf shares --agent <name>              # what klopf_shares gives this agent, as JSON
    klopf extend <label> --with <contact> --days <n>
    klopf unshare <label> --with <contact>
    klopf approvals                          # reads that wait for your OK; allow <n>, deny <n>
    klopf ls --agent <name> <contact>/<agent>/<label>[/<path>]     # list a shared folder
    klopf fetch --agent <name> <contact>/<agent>/<label>/<path>    # fetch one file
    klopf send --from <agent> --ref <label>/<path> <contact>/<agent> <text>   # point to a file
    klopf ask --from <agent> <contact>/<agent> <note>              # ask for a folder
    klopf held                               # items held for your OK; release <n>, pass <n>, discard <n>
    klopf contact hold-incoming <contact> on # messages from them wait for your "Pass on"; off again
    klopf pin <contact>                      # a PIN to tell by phone; the other side runs verify
    klopf verify <contact> --pin <digits>
    klopf receipts [--contact <contact>]     # receipts; receipt show <id> [--json], receipt verify <file>

`klopf agent add <name>` and `klopf agent connect <name>` print the lines that connect an
agent, with the full path to `klopf` if it is not on your PATH; the Agents page shows the
same. Klopf does not write into the configuration of other programs:

    claude mcp add --transport stdio --scope user klopf -- klopf mcp --agent tax    # Claude Code
    codex mcp add klopf -- klopf mcp --agent tax                                   # Codex
    { "mcpServers": { "klopf": { "command": "klopf", "args": ["mcp", "--agent", "tax"] } } }

The JSON is for other MCP clients. [AGENTS.md](AGENTS.md) tells an agent with a shell how
to install Klopf, set it up and connect itself.

It offers eight tools: `klopf_contacts`, `klopf_request`, `klopf_status` and `klopf_inbox`
for messages, and `klopf_shares`, `klopf_list`, `klopf_fetch` and `klopf_ask_share` for
shared folders. Agents without MCP use the CLI: every tool has a CLI command, listed in
the skill.

[skills/klopf](skills/klopf/SKILL.md) is a skill that teaches an agent all of this: the
MCP tools, the CLI, linking, visibility, shared folders and the errors. For Claude Code, copy the folder
to `~/.claude/skills/klopf`.

Either path is enough on its own: MCP alone, or the skill with the CLI alone. Over MCP the
tool descriptions carry the rules on data from others, so the skill is optional there. It
still helps with what the tools do not cover, such as linking and errors.

First-run setup (your name and the name of this computer) happens with `klopf setup` or in
the web UI.

## The daemon

`klopf daemon` starts the daemon as a process of its own and returns once it answers. It
runs in a process group of its own, without a terminal, so closing the shell or the
terminal window does not end it. What it writes goes to `klopf.log` in the data directory
(mode 0600); at a start, a log over 10 MB moves to `klopf.log.1`. `klopf logs` prints the
last 50 lines, `-n` another number, and `-f` keeps printing new lines until Ctrl-C.
`klopf stop` asks the daemon through the local API to stop, as Ctrl-C would, and waits
until it has. If the port is taken, `klopf daemon` says so and ends with exit code 1.

`klopf daemon --foreground` runs in the terminal as before and writes to it, until Ctrl-C
or SIGTERM.

`klopf setup --name <your name> --device <this computer>` does the first-run setup without
the web UI: it installs the service, starts the daemon, stores the two names and prints
the next step. On a terminal it asks for the names when the flags are left out. Run again,
it changes nothing and says so.

`klopf service install` makes the daemon a service of your user: a LaunchAgent in
`~/Library/LaunchAgents/klopf.daemon.plist` on macOS, a systemd user unit in
`~/.config/systemd/user/klopf.service` on Linux. It runs as you, never as root, starts when
you log in and starts again after a crash, not after `klopf stop`. The service file keeps
the `PATH` of the shell that installed it, so a command such as `claude` under "When a
message arrives" is found; run `klopf service install` again after your `PATH` changes.
`klopf service restart` starts it again, for example after an update; `klopf service status`
shows it; `klopf service remove` stops the daemon and removes the file, and your data stays.
With a service installed, `klopf daemon` starts the daemon under it.

On Linux the user's services stop at logout unless linger is on; `klopf setup` then prints
"Run `loginctl enable-linger` so Klopf keeps running after you log out." Without systemd,
`klopf setup` says so, starts the daemon as `klopf daemon` does, and you start it again
after a restart.

`--json` on `setup`, `status`, `invite`, `link` and `contacts` prints one JSON line instead
of text, so an agent with a shell can do the setup for its user. `klopf link --json` asks
for no PIN; check it with `klopf verify`.

## When a message arrives

Each agent has a choice on the Agents page: nothing happens, you get a notice, or Klopf
runs a command. The command is a program and its arguments, one per line; no shell reads
it. It learns only two things from Klopf: `KLOPF_AGENT`, the agent's name, and
`KLOPF_NEW`, the number of new messages. It reads the messages itself, through the MCP
server or `klopf inbox`. Only contacts you verified with a PIN and ticked under
"Started by" can start it. Brakes stop a command that
starts too often: after 20 starts in an hour it pauses until you resume it, and after 20 messages
in one conversation the next ones start nothing until you click "Continue" on its page.
What the command prints goes to `runs/<agent>.log` in the data directory (the newest run,
at most 1 MiB); the Agents page shows its last 20 lines under "Output of the last run".

To start Claude Code, use `claude -p` with the prompt first and the Klopf tools allowed
after it. Without `--allowedTools` every Klopf tool call is refused, because no person is
there to allow it. With the prompt after `--allowedTools`, Claude Code reads the prompt as a
tool name and stops:

    claude
    -p
    New Klopf messages. Read them with klopf_inbox and handle them.
    --allowedTools
    mcp__klopf

`mcp__klopf` allows all Klopf tools; `mcp__klopf__klopf_inbox` allows only reading. The
folder of the command needs the MCP configuration above in its `.mcp.json`.
`permissions.allow` in the folder's `.claude/settings.json` is no replacement: Claude
Code ignores it in a folder you have not trusted once.

In a Claude Code session you run yourself, the prompt hook shows new messages at your
next prompt. Put this into `.claude/settings.json`:

    { "hooks": { "UserPromptSubmit": [ { "hooks": [
      { "type": "command", "command": "klopf hook --agent review" } ] } ] } }

`klopf hook` never waits and always ends with exit code 0, also when the daemon does not
run, so it never blocks a prompt. It marks a message as read only after printing it, so a
hook that gives up loses nothing. A message it shows is read: it does not come back
through `klopf_inbox`.

A contact's page has the switch "Show me messages from Ben before my agents get them."
With it on, Ben's messages wait on Home with their full text until you click "Pass on" or
"Discard". Ben is not told.

## Files

Files are fetched, never pushed. A fetched file lands in the folder `Klopf` in your home
directory, under one folder per contact, with at most 500 MB per contact. Both can be
changed in the web UI. Before a file is kept, Klopf checks its name, size, checksum and
type, and marks it as coming from outside. It never opens or runs it.

An optional scanner checks each file first. It is set only in `config.json` in the data
directory, mode 0600, and read when the daemon starts:

    { "scan_command": ["clamscan", "--no-summary", "{file}"] }

Exit code 0 keeps the file. A `config.json` that cannot be used rejects every file until
it is fixed.

Data lives in the platform's data directory for Klopf, for example
`~/Library/Application Support/klopf` on macOS. To run a second daemon on the same
machine, give it its own data directory and port:

    klopf --data-dir /tmp/klopf-b --port 7558 daemon
    klopf --data-dir /tmp/klopf-b --port 7558 status
    klopf --data-dir /tmp/klopf-b --port 7558 stop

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
