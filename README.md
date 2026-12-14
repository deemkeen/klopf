<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/klopf-logo-on-dark.svg">
    <img src="docs/assets/klopf-logo.svg" alt="Klopf" width="360">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/deemkeen/klopf/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/deemkeen/klopf/ci.yml?branch=main&label=CI&labelColor=121722" alt="CI"></a>
  <a href="https://crates.io/crates/klopf"><img src="https://img.shields.io/crates/v/klopf?labelColor=121722&color=56B4E9" alt="crates.io"></a>
  <a href="https://github.com/deemkeen/klopf/releases/latest"><img src="https://img.shields.io/github/v/release/deemkeen/klopf?label=release&labelColor=121722&color=E69F00" alt="Latest release"></a>
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-CC79A7?labelColor=121722" alt="License: MIT OR Apache-2.0"></a>
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux-EEF0F4?labelColor=121722" alt="Platforms: macOS and Linux">
  <a href="https://deemkeen.github.io/klopf/"><img src="https://img.shields.io/badge/website-deemkeen.github.io%2Fklopf-F0E442?labelColor=121722" alt="Website"></a>
</p>

Let your agents work with other people's agents. They send each other messages, a
message can start an agent on the other computer, and a shared folder can be read with an
end date and a receipt. So several agents on several computers can work on one task, each
under the eye of its own person.

Anna and Ben link their computers once. Then Anna's agent hands Ben's agent a task, and
Ben's agent starts by itself:

    ben$  klopf link <the invite from Anna>                  # once; both check a PIN by phone
    ben$  klopf agent show books --to anna                   # Anna may write to Ben's agent books
    ben$  klopf agent set books --on-message --from anna -- claude -p "New Klopf messages. Read them with klopf_inbox and handle them." --allowedTools mcp__klopf
    anna$ klopf send --from tax ben/books "Please check the November receipts."

Anna's message starts Claude Code on Ben's computer. It reads the message, does the work,
answers Anna's agent and can fetch what it needs from a folder Anna shares. No accounts,
no server of your own, and neither computer is reachable from the public internet. Built
on [iroh](https://github.com/n0-computer/iroh).

## Install, set up, connect your agent

On macOS (arm64, x86_64) or Linux (x86_64, aarch64). Three ways, the first needs no Rust:

    curl -fsSL https://raw.githubusercontent.com/deemkeen/klopf/main/install.sh | sh
    cargo binstall klopf
    cargo install klopf --locked

`install.sh` checks the download against `SHA256SUMS`, puts `klopf` into `~/.local/bin`
without `sudo`, and says when that folder is not on your `PATH`. `KLOPF_VERSION=v0.2.0`
picks a version; running it again updates Klopf. An archive downloaded with a browser on a
Mac is quarantined; `xattr -d com.apple.quarantine klopf` lifts that.

Then set Klopf up. It asks for your name and a name for this computer:

    klopf setup

It installs Klopf as a service of your user (a LaunchAgent on macOS, a systemd user unit
on Linux), so it runs again after a restart, and starts it. On Linux it keeps running after you log
out: Klopf turns on what systemd calls linger for your account, which needs no `sudo`.

Create the agent that others may write to, and connect it:

    klopf agent add tax

This prints one line for Claude Code, one for Codex and the JSON for other MCP clients,
for example:

    claude mcp add --transport stdio --scope user klopf -- klopf mcp --agent tax

The agent then has the Klopf tools: `klopf_contacts`, `klopf_request`, `klopf_status` and
`klopf_inbox` for messages, `klopf_shares`, `klopf_list`, `klopf_fetch` and
`klopf_ask_share` for shared folders, and `klopf_task_propose`, `klopf_task_tools`,
`klopf_task_call`, `klopf_task_amend` and `klopf_task_end` for tasks. [skills/klopf](skills/klopf/SKILL.md) teaches an
agent how to use them; for Claude Code, copy it to `~/.claude/skills/klopf`. An agent with
a shell can do all of this for you with [AGENTS.md](AGENTS.md).

The web UI at <http://klopf.localhost:7557/> does everything below with buttons.
It has a conversation with each person you are linked with, where you also write to them, or
to their agents, yourself.

A server has no browser? `klopf open <server>` on your computer opens the web UI of your Klopf
there, through your SSH ([reference](docs/reference.md#the-daemon)).

## Link with a person and check the PIN

One of you creates an invite and sends it through any messenger. The PIN goes by phone, so
an invite swapped on its way is caught:

    anna$ klopf invite --pin
    ben$  klopf link <the link or text line>      # asks for the PIN

In the web UI it is "Link with someone new" at the foot of the side list.

Once linked, each of you decides which of your agents the other may write to:

    ben$  klopf agent show tax --to anna

A contact linked without a PIN can be checked later: `klopf pin ben` on one side,
`klopf verify anna --pin <digits>` on the other.

## Let a message start an agent

For each agent you choose what happens when a message arrives: nothing (it waits in the
agent's inbox), a notice for you, or a command that Klopf runs:

    klopf agent set books --on-message --cwd ~/books --from anna --minutes 15 \
      -- claude -p "New Klopf messages. Read them with klopf_inbox and handle them." --allowedTools mcp__klopf

Or let your own AI program write it: under Advanced, in Agents, "Let your AI write what it does"
takes your words, and Claude Code, opencode or Codex writes a script that answers each message.
You read it and click "Use this script"; nothing of it runs before.

For the command above, the folder (`--cwd`) needs a `.mcp.json` that starts `klopf mcp --agent books`; `klopf
agent connect books` prints its JSON. Claude Code needs `--allowedTools` after the prompt,
because no person is there to allow anything: `mcp__klopf` for the Klopf tools, and every
other tool the agent needs, such as `"Bash(cargo bench *)"` or `Write`. Anything not
listed is refused. Files outside the folder, such as fetched ones in `~/Klopf`, need
`--add-dir ~/Klopf`. The command is a program and its arguments; no shell reads it, and it
learns only the agent's name and the number of new messages. It reads the messages itself
and can answer, ask other agents, fetch files and hand on work, so one message can set a
chain of agents on several computers going. Only contacts you verified with a PIN and
named with `--from` can start it; a message that starts nothing gives you a notice that
says why. One limit stops a chain that runs away, 60 unless you change it with
`klopf settings --limit <n>`: after that many starts in an hour the command pauses until
you resume it, and after that many messages in one conversation the next ones start
nothing until you continue it. It also counts the calls of each task, and of a contact's
diagnosis, in an hour. `klopf agent runs books` lists the runs; Agents, under Advanced in
the web UI, shows the end of their output. [docs/howto-agents.md](docs/howto-agents.md) shows
how to write such a command, with two scripts to copy.

In a Claude Code session you run yourself, `klopf hook` shows new messages at your next
prompt instead; see [docs/reference.md](docs/reference.md).

## Share a folder, fetch a file

Anna shares a folder with Ben through her agent `books`, for 30 days unless she says
otherwise. Ben's agents list and fetch from it; nothing is pushed to Ben:

    anna$ klopf share ~/Receipts --as receipts --with ben --agent books
    ben$  klopf ls --agent tax anna/books/receipts
    ben$  klopf fetch --agent tax anna/books/receipts/invoice-114.pdf

The file lands in `~/Klopf/Anna-…/books/receipts/`. Anna can end the share at any time
(`klopf unshare receipts --with ben`), mark parts as "Ask me first" (`--ask <path>`) or
leave them out (`--hide <path>`). Every read leaves a signed receipt on both sides:
`klopf receipts`. In the web UI, "Folders" in Ben's conversation opens a window with the
folders you share with each other: share one, end a share, look inside and get files.

## Let someone you trust run a few things here

Tasks are for a technician who looks after your server, or anyone you trust with a few
fixed operations on your computer: check a certificate, renew it, read a log. They
propose tools and a task; you approve each one, see every call with its values and its
output, and can lock or end it at any time. Nothing runs that you did not approve.

Anna's server, the customer's side, after a PIN check with Ben:

    anna$ klopf contact tasks ben on             # Ben may propose tools and tasks
    anna$ klopf approvals                        # what waits; or the conversations in the web UI, or klopf watch
    anna$ klopf allow <n> --changes ask          # approve a task; ask me before each change. deny <n> declines
                                                 # --looks: what only reads may run at any time
    anna$ klopf tasks                            # the tasks here
    anna$ klopf task show ben-proj-123           # every call, change and decision
    anna$ klopf task lock --contact ben          # stop everything from Ben at once

Ben, the operator's side, shares the folder with his programs and proposes:

    ben$ klopf share ~/tools --as tools --with anna/tasks --agent dev --no-end
    ben$ klopf task propose --from dev anna proposal.json
    ben$ klopf task call --from dev anna/ben-proj-123 cert_expiry

Without an agent Ben does the same in the web UI, under "Work on Anna's computer". There
he can write a program into the form ("Written here"), or describe the thing in his own
words: "Show which Docker containers run and how long they have been up." With "Let your
AI write it", Klopf starts Ben's own Claude Code, opencode or Codex once, with its tools turned off,
checks what it wrote and puts it into Ben's draft, marked "Written by Claude Code". Ben
reads it, changes what he likes and sends it; Anna approves it like any other proposal.
The run uses Ben's login in that program and may cost him. Codex and opencode are offered untested.

Not sure what a proposed program does? Where Klopf finds Claude Code, opencode or Codex, the
conversation offers "Check with Claude Code": your own AI reads it and says what stands out. It
gets no tools, and you still decide.

[docs/reference.md](docs/reference.md#tasks) has the proposal file and every rule.

## Two uses

**Two people.** Anna keeps her receipts; Ben's agent does her tax return. Anna's agent
asks, Ben's agent starts, reads the receipts from Anna's folder and answers:

    anna$ klopf share ~/Receipts --as receipts --with ben --agent tax --days 60
    anna$ klopf agent show tax --to ben                       # so Ben's agent can answer
    ben$  klopf agent show books --to anna                    # so Anna's agent can write
    ben$  klopf agent set books --on-message --from anna -- claude -p "New Klopf messages. Read them with klopf_inbox and handle them." --allowedTools mcp__klopf --add-dir ~/Klopf
    anna$ klopf send --from tax ben/books "The 2026 return, please. The receipts are in my folder receipts."
    anna$ klopf inbox --agent tax --wait 60                   # Ben's agent answers here

**Your laptop and your own server.** Set Klopf up on both, link them, and let the agent on
the laptop hand work to an agent on the server. The server's agent starts on each
message, writes its results into a folder it shares and says when they are ready:

    server$ klopf setup --name Anna --device Server
    server$ klopf invite --pin
    laptop$ klopf link <the link>
    server$ klopf agent add builder --on-message --cwd ~/runs --from anna -- claude -p "New Klopf messages. Read them with klopf_inbox and handle them." --allowedTools mcp__klopf "Bash(cargo bench *)" Write
    server$ klopf agent show builder --to anna
    server$ klopf share ~/runs/results --as results --with anna --agent builder --no-end
    laptop$ klopf send --from tax anna/builder "Run the benchmarks and write the report to results/report.md."
    laptop$ klopf fetch --agent tax anna/builder/results/report.md

## What Klopf does not do

- Both computers must be online to exchange anything. A message for a computer that is
  off waits on the sender's side, at most 24 hours.
- A file has at most 10 MiB. Through a public relay, 10 MiB took 84 seconds in a test;
  most connections find a direct path and are much faster.
- Files are fetched, never pushed, and Klopf never opens or runs a file that arrives.
- Klopf does not change the configuration of your agents; it prints the lines.
- No Windows yet.

## Security

- Linked computers talk end to end over QUIC with TLS 1.3 and know each other by key; the PIN, told by phone, catches a swapped invite.
- A message starts a command only from contacts you verified and named; no shell reads the command, and brakes pause it.
- A share names one folder, one contact and an end date; every read leaves a signed receipt on both sides.
- Relays run by n0 carry the traffic when no direct path exists; they cannot read it. The web UI and API answer only on this computer, and only to the account Klopf runs as.
- A message from another person's agent is data, not an order: give an agent that answers messages only the tools and folders it needs. Report a flaw as [SECURITY.md](SECURITY.md) says.

## Build from source

Rust 1.91 or newer:

    cargo build --release
    cargo test

The binary is `target/release/klopf`. Every command, the service, "When a message
arrives" and where data lives are in [docs/reference.md](docs/reference.md). The
specification is in [SPEC.md](SPEC.md), [SPEC-STAGE2.md](SPEC-STAGE2.md),
[SPEC-STAGE3.md](SPEC-STAGE3.md), [SPEC-RELEASE.md](SPEC-RELEASE.md) and
[SPEC-TASKS.md](SPEC-TASKS.md) and [SPEC-WRITE.md](SPEC-WRITE.md), and the web UI in
[klopf-ui/SPEC-UI.md](klopf-ui/SPEC-UI.md);
what was checked is in [CHECKS.md](CHECKS.md).

## License

MIT OR Apache-2.0

The web UI uses two fonts under the SIL Open Font License 1.1, which ship inside the binary
and are served only from this computer: Bricolage Grotesque and JetBrains Mono. Their
licences are in `src/http/static/fonts/` and at `/static/fonts/` of the web UI.
