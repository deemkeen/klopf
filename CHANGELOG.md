# Changelog

What changed in each version of Klopf. Versions follow [Semantic Versioning](https://semver.org);
the newest comes first. A release takes its text from its section here.

## Unreleased

- The web UI becomes the portal (`klopf-ui/SPEC-UI.md`), in steps. U0: new colours and type,
  a dark theme from the same tokens, and a side list on every page: Klopf first, then
  everyone linked, those with a decision waiting first. Each row shows whether Klopf reached
  that computer ("reached 10:05") or could not deliver to it ("not reachable since 03:10").
  The two fonts ship inside the binary; no page loads anything from elsewhere.
- U1: a conversation for each contact, at `/contacts/<id>`: everything that happened with
  Ben, oldest first, by day, and what waits for you at its end: a read to allow, a proposal,
  a change of a task or a call to run. A task is approved in three steps ("Tell me more",
  then "Ask me each time" or "Run right away", then "Approve for 3 days"), and only the last
  one decides. Ben's own words and what his programs printed stay in his bubble, never in
  Klopf's sentence. An ended task leaves "Open the record" (`/tasks/<agent>`) and "Export the
  record". The page with the switches moves to `/contacts/<id>/sheet` ("What Ben may do").
- U3: linking and sharing are guided in the web UI. "Link with someone new" asks who has
  the invite: "I invite someone" makes one with a PIN and waits until the other side has
  typed it; "I have an invite" takes the invite and its PIN in one form. "Share a folder",
  now in the head of each conversation, asks which folder, for how long and which files
  ask first (ticked from the folder's files), then shows a summary; nothing is stored
  before "Share". The full share form stays under "More choices".
- U4: a new sheet for each contact at `/contacts/<id>/sheet`: what Ben may do (the read
  tools he may run at any time, whether he may propose tasks, each folder you share with
  him with "30 more days" and "Stop sharing"), files from him and the types you accept, his
  record, and "If something feels wrong" with Lock and End the link, each asked once. The
  former contact page is under "Advanced" at `/contacts/<id>/advanced`. A locked contact's
  conversation shows a dark line under its head, and "Unlock Ben" first names a task you
  approved that may run again; it unlocks only with "Yes, unlock".
- U5: the old Home and the top bar are gone. `/` is Klopf's conversation alone. What waited
  on Home now waits where it belongs: held messages and asks, and asks for a folder, in the
  contact's conversation; a paused command and a failed invite in Klopf's conversation.
  "Advanced", at the foot of the side list, opens `/advanced` with tabs: "This computer"
  (invites, pasting a link, your address, the settings), Contacts, Agents, Records and
  Activity. The colors switch moved into the head of the side list. Sentences name the new
  places ("under Advanced, in Agents", "in Ben's conversation") instead of "Home" or "the
  Tasks page".
- U6: notes and files in a conversation. The person has a mailbox of their own and is
  addressed as the contact alone (`klopf send --from books anna "…"`); agents stay
  `anna/books`. Only a contact checked with a PIN may write to it, and no agent can write as
  the person. At the foot of a conversation you write a note; the paper clip points to a file
  in a folder you share with the contact. A note with a file asks "Get the file" or "Not
  now", and nothing is fetched before; a fetched file is checked on arrival and "Show in
  folder" opens it. A new note counts at the contact in the side list and in the tab title
  until the conversation is open, and with the switch on a notice says "Ben wrote to you." A
  folder name two of your agents share with the same contact cannot be pointed to. Notes are
  in no agent's inbox and not in Activity. An older Klopf on the other side says hello
  without the feature `person`: once it has, the note field says it needs an update, and
  `POST /messages` to its person answers 409 `needs_update`; a note sent before that is
  refused there, and the conversation says so.
- The person shares folders, too. A folder shared from the portal is yours unless you pick
  one of your agents: if you have any, the guide asks "Who shares it with Ben?", with You
  first. Ben's agents find it as `ben` (`klopf ls --agent tax ben/receipts`), and a fetched
  file lands in `Klopf/<Ben>/<label>/`. `klopf share` without agents shares as you
  (database version 18 adds two indexes for notes).
- U8: "Folders" in a conversation's head opens a window like a file manager. On the left are
  the folders you share with Ben (✕ stops sharing one; "＋ Share a folder" chooses one of
  this computer's folders right in the window, with its name and how long, no chat) and the
  folders Ben shares with you ("＋ Ask for a folder" writes Ben a note; the ask page did not
  work without agents of your own and offered `_person`). The paper clip opens the same
  window to choose a file, "Share a folder" after linking opens it too, and the Contacts list
  has "Manage" at each contact. On the right is the
  chosen folder: one of yours as Ben sees it, one of Ben's listed from Ben's computer with
  "Get" for each file. Nothing changes in the protocol.
- A file whose content is not what its name says, such as a program named `.pdf`, is refused
  with that reason and the new code `wrong_content`. Before, it got `type_blocked` and "You
  do not accept this type of file from Ben", also when PDFs are accepted. A type Klopf takes
  from nobody says so too. In a conversation a refused file has "Try again" and, where it
  helps, "Change what you accept".
- The web UI shows a file that arrives within a moment of "Get" or "Get the file" without a
  reload by hand: every page that follows changes now names the state it was made at.
- U7: work on a contact's computer from the portal, without an agent. When Ben lets you
  propose tasks and you checked each other with a PIN, Ben's conversation offers "Work on
  Ben's computer" (`/contacts/<id>/work`): your tasks there, each thing a task may do with
  a field for each open value and "Do it", the output under "Ben's computer said", "Change
  the task" and "End the task"; the looks at any time Ben gave you; and what Ben approved
  for you, with "Ask again", "Change" (the form it was made with, filled in) and "Take
  away" for each thing. "New things to do" and "A new task" fill a draft
  (`/contacts/<id>/work/new`) that stays until "Send to Ben": a thing in one sentence with
  its values in braces, the command one part per line, your own program from a folder you
  share with Ben's computer for tasks, and the kind of each value. Nothing changes in the
  protocol: Ben's Klopf checks it as an agent's proposal. Only the portal sends as you; the
  API, the CLI and MCP still cannot. The conversation says what you asked, what Ben
  decided and what you did there; none of it counts as a note.
- Words of your own agents that wait for your Send stand on your side, outlined, under
  "Your agent books wrote". The badge at "Advanced" says what it counts on hover. "This
  computer" says "ask to link with you" and "Only link with people I invited". Without the
  script, Copy is gone and "Show it to copy by hand" offers the invite or address. A lock
  is told once in the conversation, also with a task open. "Show in folder" no longer
  leaves a finished process behind, and on Windows quotes the path for Explorer.
- The web UI is more compact: 15 px body text, one spacing scale, and buttons and fields of
  one height (38 px with a mouse, 44 px on a touch screen). A conversation's header, its
  items and the note field no longer touch; fields look the same on every page.
- The side list builds each contact's last line from the newest item of each kind alone,
  instead of the whole last week; a conversation reads only that week of a task's record,
  and notes are counted in the database. A new note with a file counts once at the contact,
  as in the tab title. Receipts of one second and task events with and without milliseconds
  now keep their order in the conversation.
- U2: the web UI opens with Klopf's own conversation. A knock is answered there ("Open the
  door", "Not now", "Block"), then checked with a PIN shown once; a share that ends within 3
  days gets "30 more days" or "Let it end"; and once a day, from 6 in the morning, a summary
  says how often each contact looked, changed something and fetched files yesterday. What
  you answered stays as Klopf's message (database version 17). The first start asks your
  name and this computer's name one question at a time. Reads, proposals and waiting calls
  are no longer on that page: Klopf's conversation says whose conversation has them.
- The timeline and `klopf watch` say each call in one fixed frame: "Ben is ready to: …",
  "Ben ran: … Done.", "You refused: …" and "Klopf refused: …, because <plain reason>" (was
  "Ben wants to: …", "You refused it." and "Refused: <code>.").
- Write to a contact's agent from the conversation (`klopf-ui/SPEC-UI.md`, U9). If Ben shows
  you agents, the note field has a list above it: "To Ben", or "To books, Ben's agent". The
  agent gets the note in its inbox with `from` as the contact alone, `anna`, and its answer
  comes into the same conversation, with "Answer books" under it. Nothing new travels, so
  Ben's Klopf only has to take notes.
- Forms read better: every caption stands above its field with the same gap, the filters of
  Activity are three columns (one below the other on a phone), and fields, lists to choose
  from, boxes, circles and switches look the same on every page, light and dark.
- `docs/howto-agents.md` shows how to write an agent that does something when a message
  arrives, with two scripts to copy in `examples/agents`: one that sends a message back, and
  one that asks Claude Code.

## 0.4.1 - 2026-12-11

- `klopf watch` reads a line only when a prompt asks for one. Before, it read the
  terminal all the time, also while the pager showed a program: the `q` that leaves `less`
  was taken as input, and the next `y` did nothing.
- An approval spells out a word parameter: "a word of letters, digits, dots, underscores,
  colons and dashes, …" instead of "letters, digits and ._:-, …".

## 0.4.0 - 2026-12-10

- Tasks, part one: the toolbox. A verified contact you let propose tasks (contact page or
  `klopf contact tasks <contact> on`) can propose tools: fixed commands with checked
  parameters, optionally with a program from a folder they share with your new agent
  `tasks`. Klopf fetches each program, checks its SHA-256, size and that it is text, and
  keeps it read-only. A proposal waits on Home and in `klopf approvals` with each program
  as "new program, 84 lines" or "changed program, 6 lines changed", [Show], and hints such
  as `rm` or `curl`; `klopf allow`/`deny` decide it, and it expires after 7 days. The
  Tasks page and `klopf toolbox <contact> [<tool>] [--version <sha256>]` show the toolbox.
  The names `tasks` and `diagnose` are reserved.
- Tasks, part two: the diagnosis. On a contact's page or with
  `klopf contact diagnose <contact> <tool>…`, you let a contact run some approved read
  tools at any time through your agent `diagnose`. Each call is checked against the
  tool's types and runs without a shell, in its own folder, with four environment
  variables, its time limit and the limit per hour; a repeated request is answered from
  the record and not run twice. Every call is on the Tasks page and in
  `klopf task show diagnose`. "Lock everything from Ben" (Home, the contact page,
  `klopf task lock --contact <c>`) ends a running program and refuses calls and proposals
  with `locked` until you unlock.
- Tasks, part three: tasks. A proposal may name a task: a few operations, each a tool with
  values fixed for good, for some days (at most 7, or what `klopf contact max-days` sets).
  Home shows "Ben would like for 3 days:", the operations and the proposer's words, and you
  choose "run right away" or "ask me each time" (`klopf allow <n> --changes now|ask`).
  Approved, it is an agent such as `ben-proj-123` that only Ben sees. Under "ask me each
  time" a change waits on Home with Run and Refuse. The proposer may amend a task (new
  operations, more days) and end it; you lock, unlock, end and export it on the Tasks
  page or with `klopf tasks`, `klopf task show|lock|unlock|end|export <agent>`, and remove
  an ended one on the Tasks page. The
  export holds every version of its programs with their approvals and the timeline. A
  removed or blocked contact ends its tasks.
- `klopf watch [--contact <contact>]` makes the decisions of Home in a console, for a
  server without a screen: proposals, amendments and waiting calls one at a time, `y` or
  `n`, `r` or `e` for a task's changes, `s`, `d` and `o` to read a program, its changes or
  an output, and `l` to lock everything from a contact. It needs a terminal; Enter alone
  and Ctrl-C decide nothing. The API adds `GET /contacts/{id}`.
- For the one who calls: `klopf task call --from <agent> <contact>/<agent> <op>
  [param=value …]`, for a task's agent or `diagnose`, and over MCP `klopf_task_call`; the API adds `POST /tasks/call`,
  `GET /tasks/diagnose`, and `diagnose` and `locked` on contacts.
- For the one who proposes: `klopf task propose --from <agent> <contact> <file>`,
  `klopf task tools --from <agent> <contact>`, `klopf task amend` and
  `klopf task end --from`, and over MCP `klopf_task_propose`, `klopf_task_tools`,
  `klopf_task_amend` and `klopf_task_end`. The API adds `GET /toolbox`,
  `POST /tasks/propose`, `POST /tasks/tools`, `POST /tasks/amend`, `POST /tasks/end`, the
  task routes under `/tasks/{agent}`, and `mayPropose` and `maxDays` on contacts. A
  refusal starts with its code (`bad_proposal: …`, `no_answer: …`) over MCP and in the CLI.
  With "Ask me before anything is sent" on, a proposal, amendment, end or call is held and Klopf says so;
  reading a toolbox is never held. Amend and end take a task's name or its agent.
  `klopf task call` exits with 2 when there is no answer yet or the call is held.
- A task's timeline also shows when you approved its tools and when you locked or
  unlocked its contact, and a refused call with its values. `klopf allow` names the task
  it started and when it ends, and `klopf approvals` shows a proposal as Home does, with
  `klopf toolbox … --version` to read each new program. An amendment marks its operations
  "New:" and "Changed:", and a changed tool names the diagnosis and the tasks that use it.
  The contact page sets the longest task a contact may propose, and says why "may propose
  tasks" could not be turned on. A notice names the task a proposal starts or changes. Home says after an approval
  what `klopf allow` says. Home, `klopf watch` and `klopf approvals` show every tool with
  how it runs and its parameters. A usage error of the CLI exits with 1. A call's answer is
  cut to one message of 16,384 bytes (`truncated`); the person's timeline keeps the output up to the tool's `max_output`. A
  `text` parameter takes at most 12,288 bytes. A task op whose tool changed so that a fixed
  value no longer fits answers `tool_changed` instead of taking other values. Nothing is
  sent from an agent the contact cannot see. `watch`, `klopf approvals` and `klopf task
  show` escape control characters; `klopf task show` prints versions and outputs.
  Approving checks a proposal again against what changed since it arrived. An answer held
  for you reaches no agent until you pass it on. The diagnosis of a contact no longer
  verified is locked.
- One limit for how often a command may start: 60 starts in an hour and 60 messages per
  conversation, instead of 20 each. It also counts the calls of each task, and of a contact's diagnosis, in an hour. Change it from 1 to 1,000 on the Agents page or with
  `klopf settings --limit <n>`; `klopf settings` prints it. A change shows in Activity and
  gives a notice. No agent can change it.
- `klopf continue <message-id>` and `POST /api/conversations/{id}/continue` let a
  conversation past the limit start the command again, as "Continue" on its page does.
- On a computer without Klopf set up, commands say "Run `klopf setup` first." instead of
  `klopf daemon`.
- `klopf ask` says the ask is on its way and how to see its state, instead of "Asked.".
- A fetch's state over MCP carries `kind`, like messages and asks. The API and MCP say a
  bad `deadlineMinutes` in minutes.
- The docs: `--from` replaces the list of who may start a command, sharing a folder
  makes the agent visible, every command and option is in the reference (a test keeps
  it so), and AGENTS.md and the skill list the same decisions as the user's.
- A program ended while it ran (its time limit, the daemon stopping, a lock or an end)
  answers with what it wrote so far, and `watch` and the timeline say "Started, then
  ended: <code>."; one killed by a signal answers `failed` with `exit` 128 + the signal.
  A call waiting behind another checks again, once it may start, everything the person
  decided meanwhile; an allowed one says so in the timeline, and answers `interrupted` if
  Klopf stops before it starts.
- The tasks of a contact no longer verified are locked until a new PIN check, and the
  Tasks page says so. A removed contact's tasks and diagnosis calls stay on the Tasks
  page, under "a removed contact (…)".
- A call goes out marked as one: a contact's Klopf refuses a call to an ordinary agent with
  `not_found` instead of putting it in that agent's inbox. A program's SHA-256 is checked
  right before it starts, also after waiting for the call before it. A blocked or removed
  contact gets no diagnosis, and a running diagnosis read of theirs ends.
  `DELETE /api/agents/{name}` answers 409 for Klopf's own agents.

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
