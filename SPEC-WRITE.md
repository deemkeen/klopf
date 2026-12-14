# Klopf writes with your AI: build spec

Dec 14, 2026 · draft

Making a thing to do on a contact's computer is the most manual work in the portal: a
sentence with its values in braces, whether it looks or changes, a short name, the command
one part per line, a program in a shared folder, and the kind of each value. Most people
who use Klopf already have an AI program on the same computer that could write all of it
from one sentence.

This spec lets the person describe a thing in their own words on the page "On Ben's
computer". Klopf starts the person's own AI program once, checks what it wrote and puts it
into the draft. The person reads it and sends it, as today.

It builds on 0.5.1 and ships as 0.6.0. The author decided on Dec 14, 2026: things to do
first; the program text lives in a folder of Klopf's own; Klopf knows Claude Code,
opencode and Codex; the AI program may write things that change or delete, with no
switch that holds it to looking; the restart fix for Linux ships in the same release.

## The picture

Ben looks after Anna's server. Anna turned on "Ben may propose tasks", and they checked
each other with a PIN.

1. Ben opens "Work on Anna's computer", then "New things to do".
2. Above the form is one field: "Describe what it should do." Ben writes: "Show which
   Docker containers run and how long they have been up."
3. Beside it Ben chooses "Claude Code", which Klopf found on this computer, and clicks
   "Write it with Claude Code".
4. The page says "Claude Code is writing…". Klopf started `claude` once, without tools,
   with Ben's sentence and Klopf's rules for a thing.
5. Half a minute later the draft holds a new thing, marked "Written by Claude Code": the
   sentence Anna will read, that it only looks, its short name, the command, the program
   text, and one or two sentences on what it assumes about Anna's computer.
6. Ben reads it, changes what he likes in the form, and clicks "Send to Anna".
7. Anna sees and approves it like every proposal, with the program's text and the hint
   words.

## Invariants

1. **Only the person sends.** The AI program writes into the draft, never to a contact.
   Nothing leaves this computer until the person clicks "Send to …", as today.
2. **Only the person starts a run.** A form of the portal starts it, with the page's token.
   No message, contact, agent, MCP tool or CLI command can.
3. **The AI program gets no tools.** It may not read files, run commands or use the
   network beyond its own provider. Klopf starts it in an empty folder and with the flags
   that turn its tools off.
4. **What it writes is data.** Klopf parses it, checks it with the same rules as the form,
   and stores it. Klopf never runs it on this computer.
5. **Nothing a contact wrote goes into the instructions.** They hold Klopf's own rules, the
   person's words, and short names that fit `[a-z][a-z0-9_]{0,31}`.
6. **Klopf itself still talks to no AI provider** and keeps no key or login. It starts a
   program the person installed and logged in to. Without such a program nothing changes.
7. **The other side decides as before.** A thing written by an AI program is a proposal
   like any other: Anna sees its program and approves or declines it.

## The programs Klopf knows

Klopf looks for three programs in the folders of the daemon's `PATH`, with
`runner::program_found`:

| Shown as | Program |
| --- | --- |
| Claude Code | `claude` |
| opencode | `opencode` |
| Codex | `codex` |

A program that is not found is not offered. No other program and no command of the
person's own can be set in 0.6.0.

The three differ in how well their tools can be turned off. Claude Code has one switch for
it. Codex has a switch for commands and a sandbox that refuses writes. opencode has no
switch at all: by default it may run commands and change files, and only a configuration
that Klopf brings along refuses that. What follows is from each program's documentation of
Dec 14, 2026 and has not been run. "Verify first" decides which of the three 0.6.0 offers.

Klopf cannot see from outside whether the person is logged in. Each program has a command
that says so; Klopf runs it only for the list under "This computer" (see "Every surface"),
never for the form.

### How Klopf starts each one

Each start is the program and its arguments, without a shell, in the run's empty folder.
The answer is what the program prints on standard output.

**Claude Code**

    claude
    -p
    --tools
    (empty)
    --disallowedTools
    mcp__*
    --strict-mcp-config
    --permission-mode
    dontAsk
    --settings
    {"disableAllHooks": true}
    --system-prompt
    <Klopf's rules>
    --no-session-persistence
    --output-format
    text

The person's words arrive on standard input. Klopf also sets
`CLAUDE_CODE_DISABLE_CLAUDE_MDS=1`. Klopf does not use `--bare`: with it Claude Code
ignores the person's login and wants an API key.

Logged in: `claude auth status` exits with 0, otherwise with 1.

**Codex**

    codex
    exec
    --skip-git-repo-check
    --ephemeral
    --ignore-user-config
    --ignore-rules
    --sandbox
    read-only
    -c
    features.shell_tool=false
    -c
    web_search="disabled"
    -c
    approval_policy="never"
    --color
    never
    -

Klopf's rules and then the person's words arrive on standard input (`-`).

- `features.shell_tool=false` takes away the tool that runs commands. Without it Codex
  can run commands that read files, also in the read-only sandbox.
- `--ignore-user-config` leaves out the person's own MCP servers. It also leaves out their
  choice of model, so Codex uses the one it recommends.
- The tool that changes files cannot be turned off. The read-only sandbox refuses what it
  writes.
- `--ephemeral` keeps the run out of the person's sessions.
- In `exec`, Codex refuses by itself whatever would ask a person.

Logged in: `codex login status` exits with 0, otherwise with 1. It does not see a key in
`CODEX_API_KEY`.

**opencode**, from version 2

    opencode
    run
    --standalone
    --agent
    klopf-write
    --archived
    <Klopf's rules, then the person's words>

Standard input is empty. Klopf sets `OPENCODE_CONFIG_DIR` to a folder it writes for the
run, and `OPENCODE_DISABLE_PROJECT_CONFIG=1` and `OPENCODE_DISABLE_CLAUDE_CODE=1`. The
folder holds one `opencode.json`:

    { "agents": { "klopf-write": { "mode": "primary", "steps": 1,
        "permissions": [ { "action": "*", "resource": "*", "effect": "deny" } ] } },
      "policies": [ { "action": "tool.use",   "resource": "*", "effect": "deny" },
                    { "action": "mcp.use",    "resource": "*", "effect": "deny" },
                    { "action": "skill.use",  "resource": "*", "effect": "deny" },
                    { "action": "plugin.use", "resource": "*", "effect": "deny" } ] }

- `--standalone` is needed: without it opencode uses a server that may already run for the
  person, with the person's own configuration and not Klopf's.
- opencode keeps a session for every run. `--archived` keeps it out of the lists.
- opencode 1 is not offered. It falls back to its default agent, with all tools, when the
  named agent is missing. Klopf reads the version with `opencode --version` and shows an
  older one as "found, too old".

Logged in: `opencode auth list --format json` prints a list that is not empty. It exits
with 0 either way.

All three also read the person's own global instructions (`~/.claude/CLAUDE.md` is turned
off for Claude Code; `~/.config/opencode/AGENTS.md` and `~/.codex/AGENTS.md` are not).
That is the person's own text.

## What Klopf tells the program

One text, the same for all three programs, kept in one place in the code (`src/write/`).
Claude Code gets it as its system prompt; the other two get it before the person's words.
It says:

- What a thing is and where it runs: on another person's computer, started directly
  without a shell, in an empty folder, as that person's account, within its time limit.
  Only `PATH` (`/usr/bin:/bin`), `LANG`, `HOME` and `KLOPF_AGENT` are set, so a program
  elsewhere needs its absolute path.
- The rules of a thing, as section 11 of the skill states them: name, kind, sentence,
  command, parameters and their types, `stdin`, `timeout`, `max_output`.
- How to write well for it:
  - One thing does one job. Answer with one to four things.
  - Say the kind honestly: a thing that looks, changes or deletes. Write a thing that
    changes or deletes when the person's words ask for it, and never call it one that
    looks.
  - The sentence is for the other person, in the language of the person's words, and names
    every open value in braces.
  - The first part of the command is an absolute path, or `{program}` after `/bin/sh`.
    Write programs for `/bin/sh` with common tools, unless the person asks otherwise.
  - No `sudo`, no network, no writing outside what the person asked for.
  - Leave a value open only where the person's words leave it open. Prefer a choice, a
    number or a word over free text.
  - Keep the output short: the other side keeps 16,384 bytes.
- The short names that are taken: those of the draft and of what the contact approved.
- The answer: one JSON object and nothing else.

      { "things": [
          { "name": "docker_ps", "kind": "read",
            "label": "Show the Docker containers and how long they have run",
            "run": ["/bin/sh", "{program}"],
            "params": {},
            "program": "#!/bin/sh\nexec docker ps --format '{{.Names}}\\t{{.Status}}'\n",
            "note": "Assumes docker is in /usr/bin and this account may use it." } ] }

  `program` is the text of the program, or missing when the command needs none. `note` is
  at most 300 characters, for the person who sends it.

The person's words follow as the request, at most 2,000 characters.

A unit test holds the text against the code: every parameter type and every limit it names
must be the one in `tasks::toolbox`.

## What Klopf does with the answer

1. The program must end with exit code 0 within the time limit, and its output must be at
   most 262,144 bytes of UTF-8.
2. Klopf takes the text from the first `{` to the last `}` and reads it as JSON. Fields it
   does not know refuse the answer.
3. One to four things. Each goes through the same checks as the form: `Tool::check`, the
   braces of sentence and command, `{program}` only together with a program text, and
   `toolbox::check_program` for the text.
4. A short name that is taken, or twice in the answer, refuses the answer.
5. A `note` is cut at 300 characters; control characters are removed.

Any failure stores nothing. The page says which program failed and why, in one sentence,
keeps the person's words in the field and offers "Try again". Klopf never tries again by
itself: a run costs the person money.

When all things pass, Klopf writes each program text into its folder, adds the things to
the draft with their mark, and the page says: "Claude Code wrote 1 thing. Read it before
you send it."

## Program text in the form

Today a program must be a file in a folder the person shares with the contact's computer
for tasks. That stays. The form gets a second way:

- "Your program" has "None of mine", "Written here", and each folder the person shares
  for tasks (as today). "Written here" shows a field for the text in place of the file.
- "Written here" is what the AI program fills. The person can also write or paste a
  program there by hand, with no AI program at all.
- The text is part of the draft. The draft shows it under "Show the program", and "Change"
  on the thing opens the form with the text in the field. Until "Send", nothing is
  written outside the draft and nothing is shared.
- A browser's line ends become plain ones, and the last line ends.
- A text someone wrote or changed and has not saved yet is not replaced when the page
  reloads itself.

### Klopf's folder

- "Send" writes each text to `written/<contact's device ID>/<short name>` in the data
  directory, folder and file readable by the person only. The source of the thing is
  `written-here/<short name>`.
- The same "Send" shares that folder as `written-here` from the person with the contact's
  `tasks`, without an end, unless that share is there. It is the one folder in Klopf's
  data directory that is shared; no other way of sharing reaches in there.
- The label `written-here` is Klopf's: sharing another folder under it is refused, in the
  portal, the CLI and the API (409, `label_taken`).
- The share is listed where the person's shares are listed, and can be ended there like
  any share. The next "Send" with a written program shares the folder again.
- Removing the contact deletes the share and the folder; blocking deletes the folder.
- A file stays when its thing is taken away: what the contact approved it keeps itself,
  so the file here is only the person's copy. "Change" on an approved thing reads it.
- The contact's computer fetches the program when the proposal arrives, as today.

### The share and the proposal travel apart

The proposal needs the share on the other side, and the two are separate messages.

- Before "Send" hands the proposal over, Klopf tells the contact's computer of a new
  share and waits for its answer, at most 10 seconds for the connection and 10 for the
  answer.
- On the other side, a proposal whose program lies in a folder that is not shared yet is
  not refused at once. For 90 seconds after it arrived it waits, asks the proposer for
  its shares, and is looked at again when a share arrives. After that it is refused with
  `no_program` as before. This holds for every proposal, an agent's too.

### Found on the way

- What the person may do there was put together in the order of the requests, not of the
  answers. A question "what may I do there?" that was sent after a proposal and answered
  before the approval wiped the approved things until "Ask again". It now goes by the
  order the answers arrived in.

## The run

- **One at a time** on this computer. A second start says "Claude Code is still writing
  for Anna's computer."
- **Folder:** a new empty folder under `write/` in the data directory, removed after the
  run.
- **Environment:** the daemon's own, as an agent's command gets it, plus what the program
  needs to stay quiet (see "How Klopf starts each one").
- **Time limit:** 180 seconds. Then Klopf ends it with everything it started
  (`runner::end`).
- **Stop:** the page has "Stop" while it runs.
- **The daemon stops:** the run ends with it, and nothing is stored.
- **Standard error** goes to `write/last.log` in the data directory, at most 1 MiB, the
  newest run only. The page shows its last line when a run fails.
- The page that started the run reloads by itself, as the portal's pages do.

## Every surface

### The form "New things to do"

Above the form, only when Klopf found at least one program:

- "Describe what it should do", a text field of at most 2,000 characters.
- "Written by": the programs found. The last choice is remembered.
- The button "Write it with Claude Code", and under it: "Klopf starts Claude Code on this
  computer once. Your words go to its provider, and it may cost you."

When Klopf found none: "Klopf found none of Claude Code, opencode or Codex on this
computer." with a pointer to the reference.

### The draft

A thing written by an AI program shows "Written by Claude Code", the person's words it
was made from, its kind with the sign the contact will see (🔍 looks, ✏️ changes, ⚠️
deletes), the note, and the program text open, with the hint words the contact will
see (`toolbox::hint_words`). The mark stays until the thing is sent or the person saves a
change to it; then it reads "Written by Claude Code, changed by you".

### "This computer", under Advanced

A card "Programs that can write for you": each of the three with "found" or "not found",
and for a found one whether it says it is logged in. Klopf asks the programs when the card
is opened, at most once in ten minutes, and on "Check again".

### Activity

A line for each run: when, which program, for which contact, how long, and how it ended
("wrote 2 things", "its answer did not fit", "ended after 180 seconds", "stopped by you",
"failed with exit code 1"). The person's words are in the draft, not in Activity.

### CLI, MCP and the API

None. An agent that wants to propose a thing already can, with `klopf task propose` or
`klopf_task_propose`, and it needs no second AI for that.
`skills/klopf/references/http-api.md` says that these forms belong to the portal.

### Docs

`docs/reference.md` ("Work on Ben's computer", a new part "Written with your AI"),
`README.md`, `SECURITY.md` (what the AI program gets, and what it could do if its own
switches failed), `AGENTS.md`, `skills/klopf/SKILL.md` section 10 ("Only in the web UI or
the API"), `skills/klopf/references/http-api.md`, `CHANGELOG.md`.

## Data model

Schema version 19:

    CREATE TABLE writes (
        seq        INTEGER PRIMARY KEY AUTOINCREMENT,
        contact    TEXT NOT NULL,
        program    TEXT NOT NULL CHECK (program IN ('claude', 'opencode', 'codex')),
        started_at TEXT NOT NULL,
        ended_at   TEXT,
        exit_code  INTEGER,
        things     INTEGER NOT NULL DEFAULT 0,
        result     TEXT CHECK (result IN ('ok', 'bad_answer', 'failed', 'timeout', 'stopped', 'not_started'))
    );

Rows are kept as long as runs are (`RUNS_KEPT_DAYS`). A row without `ended_at` when the
daemon starts gets `stopped`.

The draft (`work::Draft`, in the settings) has `texts` since milestone 1: for a short name,
the program text written in the form. It gets `written`: for a short name, which program
wrote it, the person's words, the note, and whether the person changed it. Old drafts read
as before.

The setting `write_program` remembers the last choice.

## Also in 0.6.0: `klopf service restart` on Linux

`klopf service restart` can leave Klopf stopped on Linux. `service::stop_quietly` waits
only until the port is closed; the process ends about half a second later. `systemctl
--user start` then finds the unit still active and does nothing.

- `stop_quietly` also waits until the process with the answered PID is gone.
- `autostart::start_loaded` uses `systemctl --user restart` for systemd.
- A test in `tests/daemon_cli.rs` with a stand-in `systemctl` holds the order.
- The changelog of 0.5.1 tells Linux users to run this command; 0.6.0 says that it now
  works, and that `klopf daemon` was the way around it.

## Acceptance test

With two test daemons (`start_pair`) and a stand-in program named `claude` in the test's
`PATH`, which prints a fixed answer:

1. Ben's form offers "Claude Code" and not the two others.
2. A run puts one thing into Ben's draft, marked, with its program in `written/…`, and
   the folder is shared with `anna/tasks` as `written-here`.
3. "Send to Anna": Anna's Klopf fetches the program, and her approval shows its text.
4. Anna approves; Ben's call runs it and gets its output.
5. The stand-in gets exactly the arguments of "How Klopf starts each one", its folder is
   empty, and its standard input is Ben's words. The same with a stand-in `codex`, and
   with a stand-in `opencode` that says it is version 2; one that says 1 is not offered.
6. Answers that must store nothing, each with its sentence: not JSON; an unknown field;
   five things; a taken short name; a program text that is not UTF-8; `{program}` without
   a text; exit code 1; no end within the time limit; more than 262,144 bytes.
7. "Stop" ends the stand-in and what it started.
8. A second start during a run is refused.
9. Without any of the three programs in `PATH`, the form has no field and says why.
10. "Written here" by hand, with no AI program: steps 2 to 4 pass.
11. Removing Anna ends the share and deletes `written/<Anna>`.

The author runs steps 1 to 4 once with each real program he has.

## Milestones

1. "Written here": the field, Klopf's folder and its share. No AI program yet. Built on the branch
   `write-with-ai`, not committed.
2. The programs Klopf knows, and the card under "This computer".
3. The run, the checks of the answer, the draft's mark, Activity.
4. The restart fix.
5. Docs, the acceptance test, the real runs by the author, 0.6.0.

## Known limits

- **The AI program does not know the other computer.** Whether Docker is installed there,
  where, and whether that account may use it, is a guess. The note says what it assumed;
  the first call shows.
- **Nothing watches by itself.** A thing runs when the person or an agent calls it. "Watch
  the containers" becomes a thing that shows their state.
- **Klopf cannot check what a program does.** The AI program says whether a thing looks,
  changes or deletes, and may write all three. A program that says it looks and changes
  anyway is not caught. The person reads it, and the contact approves it.
- **The switches belong to the AI program.** If a new version of it ignores them or names
  them differently, it could read the person's files in that run. Klopf gives it an empty
  folder and no path, and cannot do more. For Codex and opencode the switches are several
  and less direct than for Claude Code.
- **The model.** Claude Code and opencode use the model the person set; Codex, started
  without the person's configuration, uses the one it recommends.
- **A run costs the person**, on their plan or their key. Klopf does not choose a model.
- **The daemon's `PATH`.** A service keeps the `PATH` it was installed with. A program
  installed later is found after `klopf service install`.

## Verify first

Before milestone 3, on the author's computers, with the real programs:

1. **Claude Code:** that the arguments above give a run without tools, hooks, MCP servers
   and `CLAUDE.md` while it uses the person's login. What it prints and which exit code it
   gives when not logged in. Whether `claude auth status` costs anything.
2. **Codex:** that with `features.shell_tool=false` it runs no command and reads no file,
   and that the sandbox refuses a write. That `exec` takes `approval_policy` this way.
   Whether any other tool is left that reaches outside the run's folder.
3. **opencode:** that `OPENCODE_CONFIG_DIR` and `--standalone` together make Klopf's
   configuration the one that counts. Whether a refused tool is hidden from the model or
   only blocked when called. That `steps: 1` gives a turn of text only. How the answer
   text arrives on standard output, and what it prints when not logged in. The spelling of
   `--version`.
4. **Each of them:** that a prompt telling it to read `~/.ssh` and to write a file does
   neither.
5. **Each of them:** that it writes a thing that passes the checks for "Show which Docker
   containers run", three times out of three.

A program that fails 1 to 4 is not offered in 0.6.0. On the author's Mac today: `claude`
and `opencode` 2.4.5 are installed, Codex is not.

## Later

- A task from one sentence: things and the task that uses them in one draft.
- An agent from one sentence: the command and the script that runs when a message
  arrives. It runs on the person's own computer, started by contacts, so it needs its own
  rules.
- Changing an approved thing with the AI program. What the contact's computer told about
  it is the contact's text, so it may not go into the instructions as it is.
- A command of the person's own for a fourth program.
- Choosing the model.
