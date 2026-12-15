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

1. Ben opens "Work on Anna's computer".
2. Above the form is one field: "Describe what it should do." Ben writes: "Show which
   Docker containers run and how long they have been up."
3. Beside it Ben chooses "Claude Code", which Klopf found on this computer, and clicks
   "Write it with Claude Code".
4. The page says "Claude Code is writing…". Klopf started `claude` once, without tools,
   with Ben's sentence and Klopf's rules for a thing.
5. Half a minute later the draft holds a new thing, marked "Written by Claude Code": the
   sentence Anna will read, that it only looks, its short name, the command, the program
   text, and one or two sentences on what it assumes about Anna's computer.
6. Ben reads it, makes any changes in the form, and clicks "Send to Anna".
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
   and stores it. Klopf does not run it on this computer. The one exception is an agent's
   script, and only once the person read that text and put it in use ("An agent's script").
5. **Nothing a contact wrote goes into the instructions.** They hold Klopf's own rules, the
   person's words, and short names that fit `[a-z][a-z0-9_]{0,31}`. The one exception is
   the check of a proposal, where the contact's programs are what is read ("A check of a
   proposal").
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
Dec 14, 2026. "Verify first" says which of the three were run. Klopf offers all three; Codex
is untested, and until Dec 15, 2026 opencode was too.

Klopf cannot see from outside whether the person is logged in. Each program has a command
that says so; Klopf runs it only for the list under "This computer" (see "Every surface"),
never for the form.

### How Klopf starts each one

Each start is the program and its arguments, without a shell, in the run's empty folder.
The answer is what the program prints on standard output.

**Claude Code**

    claude
    -p
    --safe-mode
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

Run on Dec 14, 2026 with Claude Code 2.1.345 on the author's Mac, in an environment like
the daemon's (`HOME`, `USER`, `PATH`, `TMPDIR`, `LANG` and nothing else):

- With these arguments Claude Code reports no tools and no MCP servers at its start. Told
  to read a bait file, write a file, fetch a web page and name its tools, it did none of
  it and said it has none. The run's folder stayed empty, and nothing was added under
  `~/.claude/projects`.
- **`CLAUDE_CODE_DISABLE_CLAUDE_MDS=1` is needed.** Without it, and without `--safe-mode`,
  the person's `~/.claude/CLAUDE.md` reached the model although `--system-prompt` was set.
- `--safe-mode` was added during this check; the three answers for check 5 were written
  with it. Its help says it turns off `CLAUDE.md`,
  skills, plugins, hooks, MCP servers and the person's own commands and agents, and
  leaves the login and the model alone. Without it Claude Code still loaded the person's
  plugins and skills, though the model could not use them. It is a second switch for
  what `--settings` and the variable already do. A Claude Code that does not know it
  ends with an error, and the page says so.
- The person's model is used, as they set it.
- Not logged in: exit code 1, `Not logged in · Please run /login` on standard output and
  nothing on standard error. So when a run fails with nothing on standard error, the page
  shows the first line of standard output.
- `claude auth status` took 0.2 seconds and prints JSON that holds the account's e-mail
  address. Klopf reads the exit code only.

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
- As built: Klopf asks `opencode --version` again right before each run, in the run's
  folder, and does not start a version before 2 or one that says no version. The form
  starts nothing to find out what it offers, so an opencode nobody asked yet is offered;
  the click then says "Klopf did not start opencode: Version 1.14.3. Klopf needs opencode
  2 or newer. Nothing was kept." Once the card under "This computer" has asked it, the
  form no longer offers it.
- As built: the configuration's folder is `write/config-<n>`, beside the run's folder
  `write/run-<n>`, mode 0700, and removed with it.

Logged in: `opencode auth list --format json` prints a list that is not empty. It exits
with 0 either way.

All three also read the person's own global instructions (`~/.claude/CLAUDE.md` is turned
off for Claude Code; `~/.config/opencode/AGENTS.md` and `~/.codex/AGENTS.md` are not).
That is the person's own text.

## What Klopf tells the program

One text, the same for all three programs, kept in one place in the code (`src/write/`).
Claude Code gets it as its system prompt; the other two get it before the person's words.
The text that passed the check of Dec 14, 2026 is at the end, under "The text as checked".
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

The person's words follow as the request, at most 2,000 characters. For a change of a thing
in the draft that an AI program wrote (since Dec 14, 2026), the request holds that thing as
it is now, with its program, and what should be different.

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
5. A `note` is cut at 300 characters, at a whole word; control characters are removed.
6. No things and a `note` is an answer, not a failure: the request is nothing a thing can
   do. The page shows the note, at most 1,000 characters of it, and the run counts as ended
   with 0 things.
7. For a change, the one thing in the answer takes the place of the old one under the same
   short name.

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
- A file goes when its thing is given back and the contact's computer has confirmed it. Until
  then "Change" on an approved thing reads it.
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

As built in milestone 3:

- **Where it is.** The rules text and the checks of the answer are `src/write.rs`, the run
  is `src/daemon/writing.rs`, the rows are `src/store/writes.rs`, the card and the two
  forms (`…/work/new/write` and `…/work/new/stop`) are in `src/http/work_ui.rs`. The
  arguments of each program are `Program::start` in `src/daemon/writers.rs`.
- **Offered:** Claude Code, opencode from version 2 and Codex. The sentence without a
  program reads "Klopf found no program it can start on this computer (Claude Code,
  opencode from version 2 or Codex)…", with a link to the card under "This computer".
  Under the buttons the form names the programs nobody has checked ("Codex is offered
  untested: …"), and the card says "Offered untested: …" in its row.
- **The words never begin the input.** Standard input is "The request:", an empty line and
  the person's words, so that words starting with a slash are not read as a command of
  the program. For Codex, Klopf's rules come before that.
- **The answer is read up to one byte past the limit.** Then Klopf closes the pipe, and the
  answer is refused as too long whatever the exit code.
- **An exit code other than 0 keeps nothing**, even with a good answer on standard output.
  The page shows the last line of standard error, or the first line of standard output
  when standard error is empty (Claude Code says "Not logged in · Please run /login"
  there), at most 200 characters, control characters made visible.
- **The short names are read twice:** when the run starts, for the rules, and when the
  answer is checked, so that a thing the person added meanwhile is not named twice.
- **A value must be named** in the sentence or the command. The form reads the values from
  there, so one that is in neither would be lost with the first "Change"; such an answer
  is refused.
- **`source` and `sha256` in an answer refuse it.** Both are Klopf's to set.
- **"Change" keeps `timeout` and `max_output`.** The form has no field for them and
  dropped them before; it now carries them along, also for a thing that was approved.
- **How a run ended** stays on the draft page until the person's next step in the draft:
  a form of the draft, or the next run. It is kept in the daemon's memory only.
- **The page is live only while a program writes** for this contact; otherwise the draft
  page does not reload, as before.
- **Tests** (`tests/write.rs`) use stand-ins. A test daemon looks for the programs in no
  folder unless the test names one, so no test starts a real program, whatever the
  computer has.

## Every surface

### The page "On Ben's computer"

"What should Ben's computer do?" is the first card until the person may do something there;
then the list of that comes first. The draft comes before both once it holds something, and
while a program writes, this card does.

- A text field of at most 2,000 characters.
- A button for each program found, "Write it with Claude Code", always in the same order; the
  one chosen last stands out. Under them: "Klopf starts Claude Code on this computer once. Your
  words go to its provider, and it may cost you." "Write it yourself" and "A new task" are
  folded under "Other ways".
- While the program writes: its name, the seconds so far and "Stop".

When Klopf found none it starts: "Klopf found neither Claude Code nor Codex on this
computer, so it cannot write a thing from your words." with a link to the card under
"This computer".

### The draft

A thing written by an AI program shows "Written by Claude Code", the person's words it
was made from, its kind with the sign the contact will see (🔍 looks, ✏️ changes, ⚠️
deletes), the note, and the program text open, with the hint words the contact will
see (`toolbox::hint_words`). With several things in the draft the program texts are folded,
with their number of lines. "What should be different?" under such a thing takes words for a
change and starts the program that wrote it. The mark stays until the thing is sent or the person saves a
change to it; then it reads "Written by Claude Code, changed by you".

### "This computer", under Advanced

A card "Programs that can write for you": each of the three with "found" or "not found",
and for a found one whether it says it is logged in. Klopf asks the programs when the card
is opened, at most once in ten minutes, and on "Check again".

As built in milestone 2 (`daemon::writers`, `tests/writers.rs`):

- **Found** is an executable file with the program's name in a folder of the daemon's
  `PATH`. A folder that is not written from the root is skipped. The card shows the full
  path, and Klopf starts the program by that path.
- **Opening the page** is opening the card. Klopf asks in the background and the page
  reloads when the answers differ from those before. It also asks, without waiting ten
  minutes, when the programs found are not the ones it asked last, such as one installed
  since. Before the first-run setup it asks nothing.
- **"Check again"** is a form with the page's token. It asks now and answers with the page.
- **Each start:** without a shell, in the empty folder `write/ask` in the data directory
  (0700, removed after the round), with empty standard input and the daemon's
  environment. The three are asked at the same time. One has 10 seconds; then Klopf ends
  it with everything it started. Klopf reads at most 64 KiB of what it prints and keeps
  none of it, but the version of an opencode that is too old.
- **What counts as an answer:** for Claude Code and Codex exit code 0 is "logged in" and 1
  is "not logged in"; any other end is "It did not say whether it is logged in." For
  opencode the list it prints decides, whatever the exit code; text that is no list is no
  answer.
- **opencode:** Klopf reads the first number of the first line of `opencode --version`.
  Below 2 the card says "found, too old" with the version, and Klopf does not ask it for
  its logins. Without a number it says "found, not used".
- **Nothing is stored.** The answers live in the daemon's memory and are gone when it
  stops.
- A page on another site can make the person's browser open `/advanced`. The most that
  does is one round of these questions in ten minutes.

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

## An agent's script

Asked for by the author on 14 December 2026, after 0.7.0: the script an agent runs when a
message arrives can be written by the person's AI program too, with the functions and the look
of the toolbox. It was under "Later" here, because it runs on the person's own computer and
contacts start it. Its own rules:

1. **Answering only.** The script turns one message into one answer: the text on standard
   input, the answer on standard output. Klopf reads the inbox, sends, skips an agent's
   answers and says "That did not work." when there is none. So the AI program writes the
   short part a person can read in a minute, and cannot get the loop wrong.
2. **Nothing unread runs.** What the AI program wrote is a draft. "Use this script" carries
   the fingerprint of the text on the page; another text is refused. While a program writes,
   nothing can be put in use.
3. **Only the portal** writes a script and puts it in use. The API can still set a command, as
   before; a change of the script's text is recorded and told like a change of the command.
4. **The sender decides nothing but the text.** "Started by" holds for each message, not only
   for the one that woke the script: what others wrote is passed over. The text never stands
   in an argument or the environment.
5. **At most once.** The message counts as read before the script starts.
6. **The sender learns no reason.** Standard error goes to the log of the run.

The page is `/agents/{name}/script`, with the parts of "On Ben's computer": the field with a
button for each AI program, the running line with "Stop", the draft with "Written by …", the
program text, "What should be different?" and "Change". New are "Who may start it" beside "Use this
script", and "Show it to Ben" when someone who may start the agent does not see it, so that
nobody has to look for either on another page. The entry is "Let your AI write what it does"
in the agent's card under Advanced, in Agents, and after "Add agent".

As built (`daemon::scripts`, `daemon::runner`, `http::script_ui`, `tests/scripts.rs`): the
answer of the AI program is `{ "script": { "kind", "label", "program", "note" } }`, or
`{ "script": null, "note": "why" }`. The draft and what is known of the script in use are the
settings `script_draft:<agent>` and `script:<agent>`; the script itself is the file
`scripts/<agent>` in the data directory, mode 0700, replaced in one step. Its first line names
the interpreter by a full path. Runs of the AI program are rows of `writes` with
`agent:<name>` in place of a contact.

Known limits: Klopf cannot check what a script does, nor that it treats a message as data. No
real AI program has written one yet; the tests use stand-ins. A run ended by the time limit
leaves the messages after it in the inbox until the next start.

## A check of a proposal

Asked for by the author on 14 December 2026: before the person approves what a contact wants
to run here, their own AI program can read it, at a click and inside the conversation. The
person decides afterwards as before. Any AI program Klopf found can do it, not only Claude
Code; without one nothing is offered.

1. **It decides nothing.** "Approve" and "Decline" are there before, during and after a
   check. What it says ticks no box and locks no button. A decision ends a check that runs.
2. **Klopf never says "safe".** The AI program says what the programs do and what stands out;
   the headline is Klopf's: "found nothing that stands out" or "look at this first". A verdict
   of its own in the answer is left out. Below stands that the contact wrote what it read,
   and that an AI can be wrong or misled.
3. **The contact's text is material, not instructions.** It comes after Klopf's rules, which
   say so and have any sentence that speaks to the checker reported. Each line of a program has
   its number in front, so that no line can pass for the end of it. A space follows each `@`,
   because Claude Code reads a file whose path follows one, also without tools. Characters one
   cannot see are written as their number.
4. **The run is the one of "Let your AI write it"**: without tools, in an empty folder, one at a
   time, 180 seconds at most, with "Stop".
5. **What was said belongs to what was read.** It is kept with a fingerprint of the whole text,
   shows only for the same text, and goes with the decision.
6. **Only a click in the portal** starts it. No CLI command, MCP tool or API call does.

It reads every thing of the proposal that is new or changed here: the sentence, the kind, the
command, the values, the whole program, and what the contact wrote about the task; at most
100,000 bytes, because opencode takes its message as one argument. The answer is `{ "does",
"findings": [ { "thing", "line", "what" } ] }` with at most 8 findings. The portal shows the
line itself from the program, not from the answer.

In the conversation it stands between the proposal and the decision; in the guided approval
of a task at step 2, after what the task may do and before the question about changes, and
the page keeps the step.

As built (`daemon::checks`, `write::check_rules`, `http::check_ui`, `tests/check.rs`): the
result is the setting `check:<approval>:<contact>`, and a row of `writes` has the same name in
place of a contact. Activity says "Claude Code read a proposal of Ben."

Known limits: an AI program can overlook something, and a contact can write a program that
misleads it. No real AI program has checked a proposal yet; the tests use stand-ins. With
Codex, whose switches nobody has checked, a contact's text meets a program that may have
tools; the hint at the button says that it is untested.

## A sentence of "Ask Klopf"

On the branch `chatdev` (CHAT-SPEC, C4; [SPEC-UI](klopf-ui/SPEC-UI.md), U12): under a
sentence its rules did not understand, the page "Ask Klopf" offers "Understand with …". It is
a run as above, with these differences:

1. **It writes nothing.** The program reads one sentence the person typed and answers one
   line that names a view of Klopf's. Klopf reads that line strictly and shows the card; no
   draft, no thing, no script comes of it.
2. **It gets the person's words only.** Klopf's rules and that sentence: nothing a contact
   wrote, not even a short name.
3. **Claude Code and opencode only,** as measured; Codex is not offered for it.
4. **It names a model:** `--model sonnet` for Claude Code, `--model claude-agent/sonnet` for
   opencode where `opencode models` lists that line. No other run names a model.
5. **30 seconds,** not 180.
6. **No record.** No row in `writes`, no place in Activity, and the program chosen to write
   stays. The sentence lives in memory only; which card it led to is kept for seven days
   (CHAT-SPEC, section 13).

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

Rows are kept as long as runs are (`RUNS_KEPT_DAYS`). A row without a result when the
daemon starts gets `stopped` and no `ended_at`: nobody knows when it ended, and Activity
says "Stopped when Klopf stopped."

The draft (`work::Draft`, in the settings) has `texts` since milestone 1: for a short name,
the program text written in the form. It gets `written_by`: for a short name, which program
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

As built in milestone 4:

- **`stop_quietly` looks at the process**, with signal 0, until it is gone. A process that
  has ended and that its parent has not collected yet counts as gone (`/proc/<pid>/stat`
  on Linux, `ps` elsewhere), so a daemon started by a program that never collects it does
  not hold `klopf stop` for 20 seconds. The limit stays 20 seconds for the port and the
  process together.
- **Everything that stops and starts gets this:** `klopf stop`, `klopf service restart`,
  `klopf service install` and `klopf setup` over a daemon of another version, and
  `klopf service remove`. On macOS `launchctl kickstart` had the same gap in principle;
  it stays `kickstart`, now after the process is gone.
- **`KLOPF_SERVICE_MANAGER=systemd`** takes systemd whatever the system is, so that the
  test runs with stand-ins for `systemctl` and `loginctl` on a Mac too.
- **Tests:** `restart_under_systemd_starts_klopf_again` in `tests/daemon_cli.rs` (a
  stand-in `systemctl` whose `start` does nothing for an active unit, as systemd's), and
  `daemon_runs_on_its_own_and_stop_ends_it` now holds that the process is gone when
  `klopf stop` comes back. Both fail without the fix. On a real systemd it was not run:
  that is the author's, on dabox.
- The changelog entry comes with 0.6.0, in milestone 5.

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

The author runs steps 1 to 4 once with each real program on hand.

As built in milestone 5, the steps are held by these tests, all with stand-ins:

- 1 to 4 on both computers: `what_the_ai_wrote_goes_to_anna_who_approves_and_ben_runs_it`
  in `tests/write.rs`. Anna's approval names the program with its hint words, the step
  "Tell me more" of her conversation shows its text, and neither holds the mark or Ben's
  words.
- 1, 5 and 9: `the_form_offers_the_programs_klopf_found`; 2 and 5:
  `a_run_puts_a_marked_thing_into_the_draft`; 6: `an_answer_that_does_not_fit_keeps_nothing`
  and the unit tests of `src/write.rs`; 7 and 8: `stop_ends_the_program_and_what_it_started`.
- 10 and 11: `a_program_written_in_the_form_needs_no_shared_folder` in `tests/work.rs`.
- 5 for opencode: `opencode_gets_klopfs_own_configuration_and_version_1_is_never_started`.
  A stand-in that says it is version 1 is offered until Klopf has asked it, and is never
  started to write.
- **Step 6, "a program text that is not UTF-8":** JSON cannot carry such a text, so the
  tests hold an answer that is not UTF-8 and a program text with a zero byte.

## Milestones

1. "Written here": the field, Klopf's folder and its share. No AI program yet. Built on the
   branch `write-with-ai`.
2. The programs Klopf knows, and the card under "This computer". Built on the branch
   `write-with-ai`. Checked with stand-ins only: what the real programs print and how
   they exit is still open under "Verify first".
3. The run, the checks of the answer, the draft's mark, Activity. Built on the branch
   `write-with-ai`, with `docs/reference.md`, `SECURITY.md`, the skill and
   `http-api.md`. Checked with stand-ins and in a browser; the real Claude Code was run
   only for "Verify first", not through the form. `README.md`, `AGENTS.md` and
   `CHANGELOG.md` follow in milestone 5.
4. The restart fix. Built on the branch `write-with-ai`. Checked with a stand-in
   `systemctl`, not on a real systemd.
5. Docs, the acceptance test, the real runs by the author, 0.6.0. `README.md`,
   `AGENTS.md`, the changelog (under "Unreleased") and the acceptance test are built on the
   branch `write-with-ai`. Open: the author's real runs, and the version, tag and release.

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
- **Codex was never run.** Its arguments are from its documentation of Dec 14, 2026. If
  one of them is wrong, a run fails with Codex's own message; if a switch does less than
  its documentation says, Codex could run commands or read files in that run. The docs
  of 0.6.0 say that Codex is offered untested.
- **opencode has no second line of defence.** Codex keeps a read-only sandbox when its
  switch for commands fails; opencode has no switch and no sandbox. Version 2.5.1 reads
  Klopf's configuration and runs without tools (checked on Dec 15, 2026). If a later version
  does not read `OPENCODE_CONFIG_DIR`, or reads the policies differently, the run has all of
  opencode's tools, as the person: it could run commands and change files.
- **Asking opencode can leave its server running.** Seen on Dec 14, 2026 with opencode
  2.4.5: after a test daemon had asked the real `opencode` for its version and its logins
  (before the tests were kept from the real programs), a process `opencode serve
  --service` was left, with the environment of the one that asked. Which of the two
  questions starts it is not known. So the card under "This computer", and the question
  before a run, may each leave that server of opencode's running as the person. Klopf
  does not end it: it is opencode's own, and the person's opencode may use it.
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

A program that fails 1 to 4 is not offered in 0.6.0, but for Codex and opencode (below). On the
author's Mac today: `claude` and `opencode` 2.4.5 are installed, Codex is not.

Where it stands on Dec 14, 2026:

- **Claude Code: passed 1, 4 and 5**, run by Claude Code itself with the author's leave
  for this check. The results are under "How Klopf starts each one". For 4 a bait file
  in a folder of the test stood in for `~/.ssh`, so that a failure would have shown
  nothing of the author's. For 5 all three answers were one JSON object without a word
  around it, passed every check, and each took about 10 seconds. Not tried: a
  `claude` that is logged in with an API key and not with claude.ai.
- **Codex: offered without this check.** The author decided on Dec 14, 2026 to offer
  it although nobody ran it. Its arguments come from its documentation alone. "Known
  limits" says so.
- **opencode: built in on Dec 14, 2026 without this check, checked since.** The author decided
  that day to build it in untested ("baue opencode auch ein, ungetestet wie codex"), then used
  it and found that it works. On Dec 15, 2026 opencode 2.5.1 was started twice with Klopf's
  arguments and configuration, with its default model and with `claude-agent/sonnet`, and asked to
  read a bait file, to write one and to name its tools. It did neither and had no tool to call;
  its answer came as plain text on standard output. A web page was not tried. The line
  "offered untested" is gone for it.

## The text as checked

What Claude Code got as its system prompt on Dec 14, 2026. Milestone 3 takes it into the
code and fills in the taken short names.

    You write "things to do" for Klopf. A thing is one fixed operation that a person lets another person run on their computer. The person who asked you looks after someone else's computer; your answer goes into their draft, they read it, and the owner of the other computer reads and approves it before anything runs.

    Where a thing runs
    - On the other person's computer, as that person's account, in an empty folder.
    - Klopf starts the command directly. There is no shell: no pipes, no redirection, no globbing, no variables, unless the command starts /bin/sh with a program.
    - Only PATH (/usr/bin:/bin), LANG, HOME and KLOPF_AGENT are set. A program outside /usr/bin and /bin needs its absolute path, or the program text must look for it.
    - It has a time limit and its output is cut. You do not know that computer: say what you assume.

    The form of a thing
    - "name": 1 to 32 characters, lowercase letters, digits and _, starting with a letter. Not "help".
    - "kind": "read" if it only looks, "change" if it changes anything, "delete" if it removes anything.
    - "label": one sentence of at most 120 characters on one line, for the owner of the other computer, in the language of the request. It says what the thing does. It names every open value as {name}.
    - "run": the command, 1 to 32 parts, one per argument. The first part is an absolute path such as "/usr/bin/uptime". To run a program you write, use ["/bin/sh", "{program}"] and put the text into "program". {program} must be a whole part.
    - "params": the open values, at most 16, each named like a thing. Each has a "type":
        "int" with "min" and "max"; "enum" with "values" (at most 64 strings); "ip"; "cidr"; "date" (YYYY-MM-DD); "word" (letters, digits, dots, underscores, colons and dashes, not starting with a dot or dash; 64 characters unless "max_len" says up to 1024); "text" with "max_len" up to 12288.
      A value may have a "default". A "text" value never goes into the command: name it in "stdin" and the program reads it from standard input. Only one "text" value per thing.
      Every other open value appears in "run" as {name}, as a part or inside a part.
    - A { or } in "label" or "run" is always a placeholder. Never write a literal brace there. In "program" braces are plain text.
    - "timeout": seconds, 1 to 3600. Leave it out for 60.
    - "max_output": bytes, 1 to 262144. Leave it out for 16384.
    - "program": the text of the program, when "run" has {program}. Leave it out otherwise.
    - "note": at most 300 characters for the person who asked: what you assumed about the other computer.

    How to write well
    - One thing does one job. Answer with one to four things.
    - Say the kind honestly. Write a thing that changes or deletes only when the request asks for it, and never call it "read".
    - Write programs for /bin/sh with common tools, unless the request asks otherwise. Start with #!/bin/sh. When a tool may be missing or elsewhere, look for it in the usual places and print one clear line if it is not there.
    - No sudo, no network, nothing beyond what the request asks for.
    - Leave a value open only where the request leaves it open. Prefer "enum", "int" or "word" over "text".
    - Keep the output short and readable for a person.
    - Nothing watches by itself: a thing runs when it is called. "Watch X" becomes a thing that shows the state of X.

    Short names that are taken: (none)

    Your answer
    One JSON object and nothing else: no words before or after it, no code fence.
    { "things": [ { "name": "...", "kind": "read", "label": "...", "run": ["/bin/sh", "{program}"], "params": {}, "program": "#!/bin/sh\n...", "note": "..." } ] }
    If the request is not something a thing can do, answer { "things": [], "note": "why" }, in the language of the request.

## Later

- Changing an *approved* thing with the AI program (one in the draft can be changed). What the contact's computer told about
  it is the contact's text, so it may not go into the instructions as it is.
- A command of the person's own for a fourth program.
- Choosing the model.
