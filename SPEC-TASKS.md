# Klopf Tasks: build spec

Dec 10, 2026 · draft

A service provider does work on a customer's computers through Klopf. The provider's
agent uses an LLM; the customer's side has none. The customer approves what may run,
watches everything that runs, and can lock it at any time. The operator's LLM may write
the programs that run there and deliver them through a shared folder. Klopf does not
check what a program does: the operator is responsible for its fitness by contract, and
Klopf keeps the evidence of what ran. This spec builds on Stage 3 as it stands in the
repository.

## The picture

| Role | Has an LLM | Does |
| --- | --- | --- |
| Operator (the provider, a person) | – | Keeps the tasks in their own tracker, for example Jira |
| Dispatcher (the operator's agent, `claude -p` with Klopf and the tracker) | Yes | Reads a ticket, diagnoses, proposes a task, runs its operations, documents in the tracker |
| Customer (a person, not technical) | No | Approves the toolbox once, approves tasks, reads the timeline, locks |

The flow:

1. **Onboarding, once.** Linked and verified with a PIN. The customer turns on "Ben may
   propose tasks"; the operator shares a folder `tools` with the customer. The operator
   proposes a first **toolbox**, and the customer approves it.
2. **Ticket.** The operator's tracker has: "Customer Müller: renew the certificate of
   shop.example."
3. **Diagnosis.** The dispatcher runs read tools of the toolbox, which the customer
   allowed for good: "certificate of shop.example expires in 4 days".
4. **Proposal.** The dispatcher proposes a **task**: which tools, narrowed to what, for
   how long. If it needs a program that is not there yet, it writes one into `tools` and
   brings it with the proposal. The customer sees it in plain words that Klopf writes
   from the toolbox, and approves both in one step.
5. **Work.** The dispatcher calls the task's operations. Klopf runs them on the
   customer's computer without an LLM and returns the output. The dispatcher documents in
   the tracker.
6. **Amendment.** If something is missing, the dispatcher proposes a change to the task.
   The customer sees only the change.
7. **End.** The dispatcher closes the task, or it expires. The customer keeps the
   timeline.

At any time the customer can lock a task, or everything from that contact.

## Invariants

- Nothing runs on the customer's computer that the customer did not approve: a tool in the
  approved toolbox, called by an approved task or by the diagnosis.
- No shell ever reads a message, a parameter or a rule. A program is an absolute path,
  started directly, with a cleared environment.
- A value from a message reaches a program only after its type check, as one whole
  argument, or as standard input for the type `text`.
- What the customer reads is written by Klopf from approved data. The operator's own
  words (a task's purpose) are shown apart and marked as theirs.
- Only the approved version of a program runs. Klopf checks its SHA-256 before every
  run; a changed file does not run until the customer approves it again.
- Klopf does not limit what an approved program does. A tool's kind and label are the
  operator's declaration, and the operator is responsible for them. The approval page
  says so.
- Every version of every program is kept on the customer's side with who delivered it,
  who approved it and when, and can be exported with the timeline.
- The customer's timeline is written on the customer's computer and cannot be changed by
  the operator.
- No MCP tool on the customer's side can approve, change or unlock anything.

## The toolbox

A list of tools on the customer's computer, **one toolbox per contact**: Ben's tasks use
only Ben's tools, and a tool of the same name from another provider is another tool. The
operator proposes it, alone or with a task; the customer approves it as a whole or each
change to it. A tool either names a
program that is already there, or brings one (see "Delivered programs").

```json
{ "tools": [
  { "name": "cert_expiry", "kind": "read",
    "label": "Read when the certificate of {domain} expires",
    "source": "tools/cert-expiry.sh", "sha256": "9f2c…",
    "run": ["/bin/sh", "{program}", "{domain}"],
    "params": { "domain": { "type": "enum", "values": ["shop.example", "api.example"] } } },
  { "name": "cert_renew", "kind": "change",
    "label": "Renew the certificate of {domain}",
    "source": "tools/cert-renew.sh", "sha256": "41ab…",
    "run": ["/bin/sh", "{program}", "{domain}"],
    "params": { "domain": { "type": "enum", "values": ["shop.example", "api.example"] } },
    "timeout": 300 },
  { "name": "web_reload", "kind": "change",
    "label": "Reload the web server",
    "run": ["/usr/bin/systemctl", "reload", "nginx"] }
] }
```

| Field | Rule |
| --- | --- |
| `name` | `[a-z][a-z0-9_]{0,31}`, unique. `help` is taken |
| `kind` | `read`, `change` or `delete`. Shown as 🔍, ✏️, ⚠️. Only `read` tools can be in the diagnosis |
| `label` | The sentence the customer reads, with `{param}` placeholders. At most 120 characters |
| `run` | 1 to 32 arguments. The first is an absolute path to an existing file, or `{program}`. `{program}` stands for the stored copy of `source` and is allowed only with it. `{param}` may stand in any later argument, alone or with text around it |
| `source`, `sha256` | A delivered program: its path in a folder the proposer shares with the customer, and its SHA-256 |
| `params` | 0 to 16, each with a type (below) and an optional `default` |
| `timeout` | Seconds, 1 to 3,600. Default 60 |
| `max_output` | Bytes of standard output returned, 1 to 262,144. Default 16,384 |

### Parameter types

| Type | Accepts |
| --- | --- |
| `int` | An integer between the required `min` and `max` |
| `enum` | One of `values`: strings of `[A-Za-z0-9._:/-]`, none starting with `-` |
| `ip`, `cidr`, `date` | A valid address, network or `YYYY-MM-DD`, passed on in canonical form |
| `word` | `[A-Za-z0-9._:-]`, not starting with `-` or `.`, up to `max_len` (default 64) |
| `text` | Any UTF-8 up to `max_len` (required, at most 65,536). Only as standard input: `"stdin": "<param>"` on the tool. Never in an argument |

The approval page lists every tool with its sign, its label, its program and its
parameters.

## Delivered programs

- **Fetching.** When a proposal names a `source`, the customer's Klopf fetches the file
  from the proposer's shared folder, checks its SHA-256 and stores it read-only under
  `tools/<sha256>` in its data directory. A wrong hash, a file over 1 MiB or a file that is
  not UTF-8 text refuses the proposal. Nothing runs before approval.
- **Readable.** Only text: a script for the interpreter the tool names in `run`, any
  absolute path to an existing file. A binary is refused, so the program stays readable
  for an audit.
- **On the approval page,** per program: "new program, 84 lines" or "changed program,
  6 lines changed", with [Show] for the text or the difference to the approved version,
  and the line "Klopf does not check what this program does. Ben is responsible for it."
  Klopf also names words it finds in it, as a hint: `sudo`, `rm`, `curl`, `wget`, `ssh`,
  `nc`, `chmod`, `crontab`, `launchctl`, `systemctl`.
- **A new version** is a new `sha256` and needs approval. Until then the approved version
  stays in effect. Tasks always use the approved version of a tool; a call whose tool was
  removed, or whose fixed value no longer fits, gets `tool_changed`. No version is deleted
  while a task or the timeline refers to it.

## Diagnosis

Per contact, the customer chooses which `read` tools of that contact's toolbox it may run
at any time. Klopf keeps an agent `diagnose`, visible to the contacts that have such tools;
to each it offers only its own, with their parameters open. Every call is in the
timeline. Diagnosis has no end date; the customer can lock it or shrink it. A new version
of a tool stays in the diagnosis only if it is still `read`; the approval page says
"used by the diagnosis" and names the tasks that use the tool.

## A task

A task is an agent on the customer's side, made from a proposal. It can only use tools of
the toolbox, and may only narrow them.

### Proposal

A new message kind `task.propose`, sent by the dispatcher to the customer's Klopf. It may
carry new or changed tools in `tools`, approved together with the task:

```json
{ "name": "proj-123",
  "purpose": "PROJ-123: certificate of shop.example expires in 4 days.",
  "days": 3,
  "ops": [
    { "tool": "cert_expiry", "fix": { "domain": "shop.example" } },
    { "tool": "cert_renew",  "fix": { "domain": "shop.example" } },
    { "tool": "web_reload" }
  ] }
```

- `name`: `[a-z0-9][a-z0-9-]{0,31}`, unique among the contact's tasks. The agent is
  `<contact>-<name>`, with the contact's name reduced to `[a-z0-9-]`; a name that is taken
  refuses the proposal.
- `fix` sets parameters for good; parameters not fixed stay open, within their type.
- `days`: 1 to the customer's maximum (default maximum 7).
- Klopf checks the proposal against the toolbox. An invalid proposal goes back with the
  first error and is never shown to the customer.
- Only a verified contact with "may propose tasks" on, and not locked, can propose.
  Otherwise the proposal is refused with that reason.
- A proposal the customer does not answer within 7 days expires; the proposer gets
  `expired`.
- Proposals, amendments and closes go to the customer's agent `tasks`. Klopf creates it,
  visible to that contact, when "may propose tasks" is turned on. The operator shares
  `tools` with it, and Klopf fetches delivered programs as `tasks`.

### What the customer sees

On Home, with a notice:

> **Ben would like for 3 days:**
> 🔍 Read when the certificate of shop.example expires
> ✏️ Renew the certificate of shop.example · new program, 84 lines [Show] · uses: `rm`
> ✏️ Reload the web server
>
> Klopf does not check what Ben's programs do. Ben is responsible for them.
>
> *Ben's words: "PROJ-123: certificate of shop.example expires in 4 days."*
>
> Changes: ( ) run right away  (•) ask me each time
> [Approve] [Decline]

Approve creates the agent `ben-proj-123`: visible only to Ben, started only by Ben,
answering with the task's operations, ending after the days. The proposer gets
`approved` or `declined`.

With "ask me each time", every `change` or `delete` call waits on Home with its sentence
and its open values (a `text` in full) until the customer clicks Run or Refuse. A waiting
call is refused by itself when its deadline passes or the task is locked or ends.

### Amendment, lock, end

| | Who | What it is |
| --- | --- | --- |
| Approve, decline | Customer | The one decision on a waiting proposal or amendment. Final; a declined one must be proposed again |
| Lock, unlock | Customer | A pause of an approved task, at any time and reversible. Changes nothing approved and does not extend the days |
| End | Customer, the proposer, or the days running out | Final. The task answers only `closed` |

- **Amendment** (`task.amend`): the whole new list of operations and optionally more
  days, within the maximum. The customer sees what is added, removed or changed. Until
  approval the old operations stay in effect. An amendment still waiting when the task
  ends is void.
- **Lock** (customer): one button on the task, one on the contact ("Lock everything from
  Ben"). The contact lock also locks the diagnosis and refuses new proposals with
  `locked`. A running program is ended. Calls get `locked`. Unlock is one button too.
- **End:** `task.close` from the proposer, "End task" from the customer
  (`klopf task end <name>`), or the days run out. The timeline says who ended it. The task
  and its timeline stay until the customer removes them.
- **The contact changes:** unlinked or blocked, all its tasks end and its diagnosis and
  "may propose tasks" are off. No longer verified, all its tasks are locked until it is
  verified again.

## A call and its answer

The dispatcher sends a request to the task's agent or to `diagnose`, as the text of a
message: `{"op": "cert_renew"}` to a task, `{"op": "cert_expiry", "domain":
"shop.example"}` to `diagnose`. A field that is no open parameter, a fixed one included,
is refused with `bad_param`. `{"op": "help"}` answers with the operations, their labels and open parameters.

Each request gets one answer, as a reply:

| Case | Answer |
| --- | --- |
| Ran, exit 0 | `{"ok": true, "op": "...", "output": "...", "truncated": false}` |
| Ran, other exit | `{"ok": false, "op": "...", "error": "failed", "exit": 2, "output": "..."}` |
| Refused | `{"ok": false, "error": "not_json" \| "unknown_op" \| "bad_param" \| "refused_by_customer" \| "locked" \| "closed" \| "tool_changed" \| "expired" \| "rate_limited"}`, with `param` and `expected` for `bad_param` |
| Interrupted | `{"ok": false, "op": "...", "error": "interrupted"}` |
| Too long | `{"ok": false, "op": "...", "error": "timeout"}` |

- **A short deadline.** A call has a deadline of 15 minutes unless the dispatcher sets
  another (at most 24 hours). A call that arrives later, after the customer's computer was
  offline, does not run: `expired`. A change should not run hours after it was asked for.
- **Never twice.** A call that is sent again with the same request ID gets the stored
  answer; the program does not run a second time. `klopf task call` and the MCP tool
  retry this way.
- **Interrupted.** If the daemon stops during a run, the program is ended and the answer
  is `interrupted`. It is not run again by itself.
- **The limit.** A task takes at most the limit (below) of calls an hour, the diagnosis
  as many per contact; past that, calls get `rate_limited`. Nothing pauses, so nothing
  needs "Resume". Calls are not a conversation: the conversation limit does not apply.
- **Running.** One call at a time per task. The program starts in the task's own folder,
  `tasks/<agent>/` in the data directory, kept until the task is removed. Standard error
  stays in the customer's log. A time limit ends the program and its children. The
  environment holds only `PATH=/usr/bin:/bin`, `LANG=C.UTF-8`, `HOME` and `KLOPF_AGENT`.

## The limit

One number for every limit on how often something may start or run, instead of Stage 3's
20 and a separate one for tasks. Other limits, such as sizes and the pace of notices, stay
as they are. It is a setting of the computer: **"Limit", default 60, from 1 to 1,000.**

| Where | What is counted | When it is reached |
| --- | --- | --- |
| An agent's command (Stage 3) | Starts in the last hour | The command pauses and the person gets a notice, as today. "Resume" starts it again |
| A conversation (Stage 3) | Messages that may start a command | Further messages start nothing. "Continue" allows as many again |
| A task | Calls in the last hour | Calls get `rate_limited` |
| The diagnosis | Calls of one contact in the last hour | Calls get `rate_limited` |

- **Set** on the Settings page and with `klopf settings --limit <n>`; `klopf settings`
  prints it. Never over MCP.
- **A change** takes effect at once, is shown in Activity and gives a notice: "The limit
  was changed from 60 to 120." Counts already made stay.
- **This changes Stage 3:** its brakes read the setting instead of the fixed 20, so the
  default rises from 20 to 60. Sentences that name the number, such as "The next 20
  messages of this conversation can start a command again.", take it from the setting.

## The timeline

Per task and for the diagnosis, on the customer's side, in sentences:

> Wed 10:02 Ben proposed the task proj-123. · 10:05 You approved it.
> Wed 10:14 🔍 Ben read when the certificate of shop.example expires. [output]
> Wed 10:20 ✏️ Ben renewed the certificate of shop.example. [output]
> Wed 10:21 Ben closed the task.

**Notices.** Right away only for what waits for the customer: a proposal, an amendment,
a call under "ask me each time". Everything else goes into one summary a day, at 18:00
local time and only if something happened: "Today Ben ran 2 changes and 5 reads in
proj-123, and closed it." It opens the timeline. Values of
parameters are shown to the customer, but not sent anywhere else. Each call names the
version of the program that ran.

**Export.** `klopf task export <name>` (and a button on the task) writes one JSON file:
the task, every tool version with its program text, who delivered and who approved what
and when, and the timeline with the outputs. It is the customer's evidence.

**The operator's side** keeps its own record of what it sent and received: proposals,
programs with their SHA-256, calls and answers. It exports the same way. With two records
of the same events, neither side depends on the other's. The operator's switch "Ask me
before anything is sent to Anna" also holds proposals and amendments, so a person on the
provider's side can read a program before it goes out.

## Approving in a console: `klopf watch`

The programs often run on a server without a screen, where nobody opens Home. The same
decisions can be made in a console on that computer, usually through SSH from the
customer's own computer: `ssh shop-server klopf watch --contact Ben`. Home and `watch` are
two ways to the same decisions; either can be used, and what one decides, the other shows
as decided.

```
$ klopf watch --contact Ben
Waiting for Ben. Ctrl-C ends watching; it decides nothing.

Ben would like for 3 days:
  🔍 Read when the certificate of shop.example expires
  ✏️ Renew the certificate of shop.example · new program, 84 lines · uses: rm
  ✏️ Reload the web server
Klopf does not check what Ben's programs do. Ben is responsible for them.
Ben's words: "PROJ-123: certificate of shop.example expires in 4 days."

[y] approve  [n] decline  [s] show program  [l] lock everything from Ben  > y
Changes: [r] run right away  [e] ask me each time  > e
Approved: ben-proj-123, until Fri 10:05.

✏️ Ben wants to: Renew the certificate of shop.example
[y] run  [n] refuse  > y
Ran, exit 0. [o] show output
```

- **What it shows:** what waits for the customer, one item at a time, oldest first:
  proposals, amendments, calls under "ask me each time". With nothing waiting it waits for
  the next. The sentences are the ones Home shows. `s` shows a program, `d` the changed
  lines of an amendment or a new version, `o` an output, all through a pager.
- **`--contact <contact>`** shows only that contact's items; without it, all contacts'.
- **`l`** locks everything from that contact at once, at any prompt.
- **The daily summary** is printed in `watch` when it is due, since a server shows no
  notices.
- **Only a person decides.** `watch` refuses to start when standard input is not a
  terminal. Enter alone decides nothing; only `y` or `n` do. There is no `--yes`, and no
  other command approves without a prompt. Ctrl-C ends watching and leaves everything
  waiting.
- **Through the local API.** `watch` uses the same calls as Home. It needs no new link,
  no new protocol and no network beyond the SSH session the customer opened.

## Where it is set

| Side | What |
| --- | --- |
| Customer, Home | Approve or decline proposals, run or refuse waiting calls, lock and unlock |
| Customer, console | `klopf watch [--contact <contact>]`: the same decisions, one at a time |
| Customer, contact page | "May propose tasks", the diagnosis tools, the maximum days |
| Customer, Tasks page | Toolbox, tasks, timelines, export |
| Operator, MCP | `klopf_toolbox` (read the customer's toolbox), `klopf_task_propose`, `klopf_task_amend`, `klopf_task_close`; calls go through `klopf_request` |
| Operator, CLI | `klopf toolbox <contact>`, `klopf task propose <contact> <file>`, `klopf task amend <contact>/<name> <file>`, `klopf task close <contact>/<name>`, `klopf task call <contact>/<name> <op> [param=value …]` |
| Customer, CLI | `klopf tasks`, `klopf task show|approve|decline|lock|unlock|end|export <name>`, `klopf task lock --contact <contact>`, `klopf toolbox [show <tool>]`; waiting calls in `klopf held` |

## Data model

- `toolbox`: one row per tool, with the approved JSON and the approved program version.
- `tool_versions`: SHA-256, the program text, the contact and device that delivered it,
  when it was approved and by which click.
- `toolbox` and `tool_versions` are per contact.
- `tasks`: name, contact, purpose, ops (JSON), state (`proposed`, `active`, `locked`,
  `ended`, `declined`, `expired`), who ended it, ends at, ask-each-time.
- `task_calls`: request ID, task, answer, so that a repeated call gets the same answer.
- `diagnosis`: contact, tool.
- `task_events`: the timeline.
- The setting `limit`, beside the other settings of the computer.

## Acceptance test

Ben is the operator, Anna the customer, linked and verified. Nothing is installed for it
on Anna's computer.

1. Anna turns on "may propose tasks" for Ben. Ben's dispatcher writes `cert-expiry.sh`
   into `tools`, shared with Anna, and proposes the toolbox with `cert_expiry`. Anna sees
   the tool, can show the program, and approves. She allows Ben `cert_expiry` for
   diagnosis.
2. Ben's dispatcher calls `diagnose` with `cert_expiry` for shop.example and gets the
   date. The call is in Anna's timeline.
3. It writes `cert-renew.sh` and proposes `proj-123` as above, bringing `cert_renew` and
   `web_reload`. A proposal with a wrong `sha256` is refused and never shown. Anna sees
   the plain text with "new program" and approves with "ask me each time".
4. It calls `cert_renew`. The call waits on Anna's Home until she clicks Run, then runs
   with the argument `shop.example`.
5. It sends `{"op": "cert_renew", "domain": "evil.example"}`: `bad_param`, nothing runs.
   A proposal using a tool not in the toolbox is refused and never shown to Anna.
6. It delivers a new version of `cert-renew.sh`. Anna sees the changed lines; calls run
   the old version until she approves.
7. The stored copy of a program is changed on disk. The next call gets `tool_changed` and
   nothing runs, until Anna approves the tool again.
8. Anna locks everything from Ben. Calls to the task and to `diagnose` get `locked`, and a
   new proposal is refused with `locked`.
9. After unlock, the dispatcher sends a `cert_renew` call again with the same request ID:
   it gets the stored answer, and the program does not run a second time.
10. Ben closes the task. Calls get `closed`; Anna's timeline shows every
   step, and the export holds both versions of `cert-renew.sh` with their approvals. A
   second task that Anna ends herself shows "Ended by you" in its timeline.

## Milestones

| | What | Done when |
| --- | --- | --- |
| T0 | The limit: the setting, Stage 3's brakes and sentences read it | Default 60; the 61st start in an hour pauses a command; `klopf settings --limit 5` makes the 6th pause it, gives the notice and shows in Activity. Can ship before the rest |
| T1 | Toolbox: rules, types, delivered programs, hashes, approval | Unit tests for every rule and type; a wrong hash and a changed program are refused |
| T2 | Calls: checking, running without a shell, answers | A test program records argv, env and stdin: only checked values arrive |
| T3 | Diagnosis | Steps 1, 2 and 8 of the acceptance test |
| T4 | Tasks: proposal, approval, ask each time, amendment, lock, end, export | Steps 3 to 10 |
| T4b | `klopf watch` | Steps 3, 4 and 8 decided in `watch` instead of Home; `watch` with a pipe as input refuses to start |
| T5 | Acceptance | The test passes with two people |

## Known limits

- **Someone has to look.** With neither Home nor `watch` open, the customer notices a
  proposal only through a notice, and on a server not at all. Proposals expire after 7
  days and waiting calls after their deadline, which is safe but slow. The operator tells
  the customer through their usual channel that something waits.
- **One file per tool.** A delivered program cannot bring helper files; what it needs goes
  into the one script.
- **Outputs may hold secrets.** What a program prints goes to the operator and stays in
  both records. The operator writes programs that print only what the work needs.
- **No sandbox,** by decision. An approved program can do whatever the customer's user
  can. The contract between operator and customer covers it; Klopf provides the evidence.
- **The customer's user, not root.** Programs run as the user that runs Klopf. Work that
  needs root needs a rule the customer's admin sets up once, outside Klopf.

## Verify first

- [x] Approving for a computer without a screen: `klopf watch` in a console on that
      computer, usually over SSH, decided by the author on Dec 10, 2026. Home stays.
      Approving one computer's tasks from another Klopf, several servers in one window,
      is a later spec of its own if `watch` is not enough.
- [x] Notices for calls: one summary a day, decided by the author on Dec 10, 2026. What
      waits for the customer still gives a notice right away.
- [x] Interpreters for delivered programs: any absolute path to an existing file, decided
      by the author on Dec 10, 2026. No fixed list.
