# Klopf Tasks: build spec

Dec 10, 2026 · built, released since 0.4.0

> This spec keeps the words of its time. "Home" in it is now the conversation with the contact
> in the web UI ([klopf-ui/SPEC-UI.md](klopf-ui/SPEC-UI.md)). What holds today is in
> [docs/reference.md](docs/reference.md#tasks).

A service provider does work on a customer's computers through Klopf. The provider's
agent uses an LLM; the customer's side has none. The customer approves what may run,
watches everything that runs, and can lock it at any time. The operator's LLM may write
the programs that run there and deliver them through a shared folder. Klopf does not
check what a program does: the operator is responsible for its fitness by contract, and
Klopf keeps the evidence of what ran. This spec builds on Stage 3 as it stands in the
repository. It ships as 0.4.0, together with the unified limit and the fixes of
"Consistency of 0.3.0", once its acceptance test passes.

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
7. **End.** The dispatcher or the customer ends the task, or it expires. The customer keeps the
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
- The customer's side has no MCP tool for tasks: no agent there can approve, change,
  unlock or end anything.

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
| `text` | Any UTF-8 up to `max_len` (required, at most 12,288, so that a call fits one message). Only as standard input: `"stdin": "<param>"` on the tool. Never in an argument |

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

Decided by the author on 14 December 2026, after a test of the portal by hand: when the
customer approves a proposal, its new tools that only read and that its task does not use
can go into the diagnosis with the same click. The portal shows the choice ticked; the CLI
takes `--looks`, `klopf watch` asks. Never for a tool that changes or deletes.

## Giving back

Decided by the author on the same day: a proposal with only `remove` takes rights away from
the operator alone, so it needs no approval. The customer's Klopf carries it out at once,
answers `approved`, and the timeline says "Ben gave back: …". A tool an open task uses is
refused as before. Together with new tools or a task, a removal waits with them.

## A task

A task is an agent on the customer's side, made from a proposal. It can only use tools of
the toolbox, and may only narrow them.

### Proposal

A new message kind `task.propose`, sent by the dispatcher to the customer's Klopf. It
holds new or changed tools in `tools`, a task, or both; both are approved in one step.
`name`, `days` and `ops` are needed only for a task:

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
- Proposals, amendments and ends go to the customer's agent `tasks`. Klopf creates it,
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
| End | Customer, the proposer, or the days running out | Final. The task answers only `ended` |

- **Amendment** (`task.amend`): the whole new list of operations and optionally more
  days, within the maximum. The customer sees what is added, removed or changed. Until
  approval the old operations stay in effect. An amendment still waiting when the task
  ends is void.
- **Lock** (customer): one button on the task, one on the contact ("Lock everything from
  Ben"). The contact lock also locks the diagnosis and refuses new proposals with
  `locked`. A running program is ended. Calls get `locked`. Unlock is one button too.
- **End:** `task.end` from the proposer, "End task" from the customer, or the days run
  out. The timeline says who ended it. The task
  and its timeline stay until the customer removes them. Its folder goes with them.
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
| Refused | `{"ok": false, "error": "not_json" \| "unknown_op" \| "bad_param" \| "refused_by_customer" \| "locked" \| "ended" \| "tool_changed" \| "expired" \| "rate_limited"}`, with `param` and `expected` for `bad_param` |
| Interrupted | `{"ok": false, "op": "...", "error": "interrupted"}` |
| Too long | `{"ok": false, "op": "...", "error": "timeout"}` |

- **A short deadline.** A call has a deadline of 15 minutes unless the dispatcher sets
  another (at most 24 hours). A call that arrives later, after the customer's computer was
  offline, does not run: `expired`. A change should not run hours after it was asked for.
- **Never twice.** A call that is sent again with the same request ID gets the stored
  answer; the program does not run a second time. `klopf task call` and
  `klopf_task_call` retry this way.
- **Interrupted.** If the daemon stops during a run, the program is ended and the answer
  is `interrupted`. It is not run again by itself.
- **The limit.** A task takes at most the limit (below) of calls an hour, the diagnosis
  as many per contact; past that, calls get `rate_limited`. Nothing pauses, so nothing
  needs "Resume". Calls are not a conversation: the conversation limit does not apply.
- **Running.** One call at a time per task. The program starts in the task's own folder,
  `tasks/<agent>/` in the data directory, kept until the task is removed. Standard error
  stays in the customer's log. A time limit ends the program and its children. The
  environment holds only `PATH=/usr/bin:/bin`, `LANG=C.UTF-8`, `HOME` and `KLOPF_AGENT`.

Decided in T2:

- `HOME` is the task's own folder, not the customer's home.
- A call is the text of a message to the task's agent or `diagnose`; the answer is a reply
  to it. `help` answers `{"ok": true, "op": "help", "ops": [...]}`, each with `op`, `kind`,
  `label` (fixed values put in, ‹name› for open ones) and `params` (`type`, `expected`,
  `default`). A missing open parameter without a `default` is `bad_param` too.
- A program that cannot be started answers `failed` without `exit`. `expected` of
  `bad_param` is the sentence of the type, such as "an integer from 1 to 90".
- The limit counts programs started in the last hour per agent and contact; refusals do
  not count. A call that waits for the one before it keeps its deadline.
- `task_calls` holds every request with its answer; `interrupted` is written at the next
  start of the daemon and sent then.

Decided in T3:

- A timeline line names the contact and then the tool's label with its values, as written:
  "🔍 Ben: Read when the certificate of shop.example expires. Done." Labels are imperative,
  and Klopf does not turn them into the past tense.
- `diagnose` is visible to exactly the contacts with at least one tool in it. A call from
  any other contact is refused like any hidden agent (`not_found`); the operator's
  `klopf task call` says so at once instead of waiting.
- `klopf task call` waits up to `--wait` seconds (default 60, at most 600); without an
  answer the answer arrives later in the inbox of `--from`, as a reply. Answers to calls
  are ordinary messages, like answers to proposals.
- In T3, `klopf task show` and `GET /api/tasks/{agent}` know only `diagnose`; `--contact`
  narrows it to one contact. `klopf task lock` and `unlock` take only `--contact`; the
  lock of one task comes in T4.
- The contact lock is a column `locked_at` on contacts; locking ends a running call of
  that contact with `locked`.

Decided in T4:

- A task proposal carries its fields at the top level of `task.propose`, beside `tools`
  and `remove`. An amendment (`task.amend`) has `name`, `ops` and optionally `days` more;
  an end (`task.end`) has `name` and is answered with `state` `done`. The approved answer
  names the task's `agent` and `endsAt`.
- The agent is refused (`bad_proposal`) if `<contact>-<name>` is longer than 32 characters
  or taken; a name taken by one of the person's own agents after the proposal arrived
  leaves the proposal waiting.
- `--changes now|ask` (API: `{"changes": ...}`) is required to approve a proposal that
  holds a task and refused for anything else; an amendment keeps the task's choice. On
  Home "ask me each time" is preselected.
- A waiting call is a row of `task_calls` in state `waiting` with an approval of kind
  `call`. It shows on Home and in `klopf approvals`; `klopf allow`/`deny` run or refuse it.
  On Run it is checked again against what the task offers then (a new version runs if
  approved since). Read calls never wait. The operator's `klopf task call` then answers
  `no_answer` with the `id`; the answer comes as a reply.
- Lock, end and the contact lock refuse waiting calls with `locked` or `ended`. A task
  whose contact is removed or blocked ends with `ended_by` `contact`; its diagnosis and
  "may propose tasks" are turned off.
- `ended_by` is `you`, `proposer`, `days` or `contact`. Proposed, declined and expired
  tasks stay only in `proposals`; `tasks` holds approved ones.
- The export is one JSON file: the task, its proposals and amendments, every program
  version of its tools with who delivered it and when it was approved, and the timeline.
- Deferred: the operator's own record (`klopf tasks --sent`, a `klopf_tasks` tool,
  `klopf task show|export <contact>/<name>` on the operator's side) and the daily 18:00
  summary notice.

Decided in T4b:

- `watch` shows proposals, amendments and waiting calls, not the reads of Stage 2; those
  stay on Home and in `klopf approvals`. With nothing waiting it prints nothing more and
  asks the daemon each second.
- A prompt takes one letter and Enter; anything else asks again. `l` at any prompt locks
  everything from that item's contact; a proposal then still waits and is shown again,
  a waiting call is refused with `locked`. After Run, `watch` waits for the answer in the
  task's timeline and prints "Ran, exit 0.", "Ran, exit N." or "Not run: <code>.", then
  offers `o` if there is output; Enter goes on.
- `s`, `d` and `o` go through `$PAGER` (default `less`) when standard output is a
  terminal, else they print. The daily summary is not printed, since it is deferred.
- An item decided elsewhere while `watch` asks answers "Already decided elsewhere, or its
  deadline passed." (Decided in T5: an expired item gives the same answer.) For
  `--contact`, `GET /api/contacts/{id}` resolves a name like every other command.

Decided in T5 (from the acceptance run and the two audits):

- Addresses on the operator's side: amend and end name a task `<contact>/<task name>`, as
  proposed; the contact's Klopf also takes the task's agent there. A call names the
  task's agent, `<contact>/<agent>` such as `anna/ben-proj-123`, or `<contact>/diagnose`.
- A refusal of a task route reaches MCP and the CLI as `<code>: <sentence>`. A proposal,
  amendment, end or call held by "Ask me before anything is sent" says so (`held`); a
  call answers 409 `held` at once. Reading a toolbox is never held, like a folder list.
- `klopf task call` exits with 2 when the call has no answer yet or is held, so that a
  script does not send it again under a new request ID.
- The task timeline also records `tools_approved`, `contact_locked` and
  `contact_unlocked`; its times are kept to the millisecond so that what happened in one
  second keeps its order. A refused call shows the values the task fixed.
- `klopf approvals` shows a proposal as Home does, with `klopf toolbox <contact> <tool>
  --version <sha256>` to read each new program; `klopf allow` names the task it started
  and when it ends. An amendment marks its operations "New:" and "Changed:". A changed
  tool says "Used by the diagnosis and the task …".
- The contact page has the maximum days. The limit counts the calls of each task, and of
  a contact's diagnosis, in an hour.
- What the operator's own Klopf refuses before sending has a code too: `not_sent` (no such
  contact or agent, not linked) and, for a call, `bad_call` (address, operation name,
  parameter or deadline).
- Approving a task whose agent name one of the person's own agents has taken is refused
  with that reason (409 over the API); the proposal keeps waiting.
- Every refusal the operator's own Klopf makes keeps its code: `bad_tool`, `not_json` and
  the others of a proposal, and `bad_call` also for what the CLI checks itself. Home,
  `klopf allow`/`deny` and `watch` say the same after a decision. A call's answer also
  arrives in the inbox as a reply to its `id`. An end, an amendment and a toolbox read are
  refused with `locked` or `not_allowed` like a proposal.
- Home, `watch` and `klopf approvals` list every tool of a proposal, removals included,
  with its program, how it runs and one line per parameter (its type and allowed values).
- A message to `tasks` is answered (`not_allowed`) even before any contact had the switch
  on. A usage error of the CLI exits with 1, so that 2 only means "sent, no answer yet".
  A non-object proposal is `not_json` here as there. Removed or blocked contacts lose
  their diagnosis and switch in the minute sweep, with or without a task.
- Home locks everything from a contact beside a proposal; unlocking is on the contact
  page. A task whose contact is locked says so on the Tasks page and in `klopf tasks`
  (`contactLocked` over the API). A tool's parameters are described in the words `help`
  and `bad_param` use.
- One message carries at most 16,384 bytes. A call's answer is cut to fit, with
  `truncated` true; the customer's timeline keeps the output up to `max_output`. A `text`
  value is at most 12,288 bytes. A call or proposal longer than one message is refused
  before sending (`bad_call`, `bad_proposal`); a toolbox too large for one answer is
  refused with `too_large`. Reading a toolbox notices a rejected request at once. After
  `no_answer`, an answer that cannot come shows as `expired` in `klopf request <id>`.
- A task never widens by itself: an op whose tool left the toolbox, or one of whose fixed
  values the tool's approved version no longer takes, stays in the task marked changed
  (the Tasks page says so), is not in `help`, and answers `tool_changed` until the task is
  amended. A call that waited for the person is checked again against the version
  approved when it runs. A `help` answer cut to one message has `truncated` true.
- Nothing is sent from an own agent the contact cannot see: their answer could not reach
  it (`not_sent`). An address of a call with no contact or no valid agent name is
  `bad_call`.
- `watch`, `klopf approvals`, `klopf task show`, `klopf toolbox` (programs and changes) and
  the output of `klopf task call` print what came from the other person with control
  characters escaped. The timeline names each call with the tool as it ran. `klopf task show` prints each call's program version
  and output under it.
- Approving checks a proposal again: a tool to remove that a task now uses, days past
  the maximum as it is then, or an operation whose tool left the toolbox can only
  be declined (409 with the reason). A task remembers which parameters it left open; a new
  version of a tool with another parameter makes that op changed too. A waiting call
  whose value the task now fixes otherwise answers `tool_changed`.
- An answer held by "Show me messages from … first" reaches no agent: a call says `held`.
- A program ended while it ran (`timeout`, `interrupted`, or `locked`/`ended` during the
  run) answers with the output so far; `watch` says "Started, then ended: <code>." and the
  timeline the same, not "Not run" or "Refused". A task of a contact no longer verified
  says it is locked until a new PIN check.
- A call goes out with `args.call: true`; a contact's Klopf refuses it with `not_found`
  when it names an ordinary agent. The program's SHA-256 is checked right before it
  starts, after any wait. A blocked or removed contact gets no diagnosis, and any change
  wakes a running call to check the contact again.
- A call the person allowed that waits for the call before it says "Allowed; runs after
  the call before it." in the timeline. If Klopf stops meanwhile, it answers
  `interrupted` at the next start, without `output`, since it never started.
- A removed contact's tasks and diagnosis calls stay on the Tasks page, under "a removed
  contact (<device ID start>)": its tasks until the person removes them (they ended with
  the contact), its diagnosis calls as the record of what ran. `klopf agent show`, `hide`
  and `set` refuse Klopf's own agents. After Run, Home and
  `klopf allow` say the call runs if the task still allows it; the timeline and the
  answer say whether it did. `klopf task call --json` prints every refusal on standard
  output too.
  Calls to `<contact>/tasks` are `bad_call`. Klopf's own agents (`tasks`, `diagnose`, task
  agents) cannot be shown or hidden by hand (409). The diagnosis of a contact no longer
  verified answers `locked`, like its tasks.
- The notice says what waits: "Ben proposes tools.", "Ben proposes the task proj-123." or
  "Ben wants to change the task proj-123." In `watch` a call line starts with its sign.

## The limit

One number for every limit on how often something may start or run, instead of Stage 3's
20 and a separate one for tasks. Other limits, such as sizes and the pace of notices, stay
as they are. It is a setting of the computer: **"Limit", default 60, from 1 to 1,000.**

| Where | What is counted | When it is reached |
| --- | --- | --- |
| An agent's command (Stage 3) | Starts in the last hour | The command pauses and the person gets a notice, as today. "Resume" starts it again |
| A conversation (Stage 3) | Messages that may start a command | Further messages start nothing. "Continue" allows as many again |
| A task, and a contact's diagnosis | Calls in the last hour | Calls get `rate_limited` |
| The diagnosis | Calls of one contact in the last hour | Calls get `rate_limited` |

- **Set** on the Agents page, next to the commands it brakes, and with
  `klopf settings --limit <n>`; `klopf settings`
  prints it. Never over MCP.
- **A change** takes effect at once, is shown in Activity and gives a notice: "The limit
  was changed from 60 to 120." Counts already made stay.
- **This changes Stage 3:** its brakes read the setting instead of the fixed 20, so the
  default rises from 20 to 60. Sentences that name the number, such as "The next 20
  messages of this conversation can start a command again.", take it from the setting.

## The timeline

Per task and for the diagnosis, on the customer's side, in sentences:

> Wed 10:02 Ben proposed the task. · 10:05 You approved it; its changes run right away.
> Wed 10:14 🔍 Ben: Read when the certificate of shop.example expires. Done. [output]
> Wed 10:20 ✏️ Ben: Renew the certificate of shop.example. Done. [output]
> Wed 10:21 Ben ended the task.

**Notices.** Right away only for what waits for the customer: a proposal, an amendment,
a call under "ask me each time". Everything else goes into one summary a day, at 18:00
local time and only if something happened: "Today Ben ran 2 changes and 5 reads in
proj-123, and ended it." It opens the timeline. Values of
parameters are shown to the customer, but not sent anywhere else. Each call names the
version of the program that ran.

**Export.** `klopf task export <agent>` (and a button on the task) writes one JSON file:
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
customer's own computer: `ssh shop-server klopf watch --contact Ben`. Home, `watch` and
`klopf allow`/`deny` are three ways to the same decisions; what one decides, the others
show as decided.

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

## Every surface

Every function has the same name, the same sentences and the same error codes wherever it
appears. The rules:

- **Customer side:** every decision can be made on Home, in `watch` and in the CLI, on the
  same list of waiting items. No MCP tool exists on the customer's side for tasks.
- **What waits is an approval.** Proposals, amendments and waiting calls join the list of
  `klopf approvals` beside the reads of Stage 2, and are decided with `klopf allow <n>` and
  `klopf deny <n>`, as reads are today. There are no separate approve commands.
- **Operator side:** every MCP tool has a CLI command with the same options, and the
  skill names both, as in Stage 2's "Two paths". Not every CLI command needs a tool.
- **Addresses:** `<contact>/<task name>` is a task at a contact, seen from the operator's
  side, for amend and end; a call goes to `<contact>/<agent>`, the task's agent there.
  `<agent>` is a task here, on the customer's side. A verb that means the same on both
  sides has the same name: `show`, `export`, `end`. Lock and unlock exist only here.

### Customer

| Function | Home and pages | `watch` | CLI | HTTP API |
| --- | --- | --- | --- | --- |
| See what waits | Home | One at a time | `klopf approvals` | `GET /api/approvals` |
| Approve or decline a proposal or amendment | Home | `y`, `n`, then `r`/`e` | `klopf allow <n> --changes now\|ask`, `klopf deny <n>`; `--changes` is required for a proposal and refused for anything else | `POST /api/approvals/{n}/allow`, `…/decline` |
| Run or refuse a waiting call | Home | `y`, `n` | `klopf allow <n>`, `klopf deny <n>` | the same |
| Show a program, a change, an output | [Show] | `s`, `d`, `o` | `klopf toolbox <contact> <tool> [--version <sha256>]`, `klopf task show <agent>` | `GET /api/toolbox`, `GET /api/tasks/{agent}` |
| List tasks, read a timeline | Tasks page | – | `klopf tasks`, `klopf task show <agent>` | `GET /api/tasks`, `GET /api/tasks/{agent}` |
| Lock or unlock a task | Tasks page | – | `klopf task lock <agent>`, `klopf task unlock <agent>` | `POST /api/tasks/{agent}/lock`, `…/unlock` |
| Lock or unlock everything from a contact | Home (lock), contact page (both) | `l` (lock) | `klopf task lock --contact <c>`, `klopf task unlock --contact <c>` | `PATCH /api/contacts/{id}` |
| End a task | Tasks page | – | `klopf task end <agent>` | `POST /api/tasks/{agent}/end` |
| Export | Tasks page | – | `klopf task export <agent> [--out <file>]` | `GET /api/tasks/{agent}/export` |
| See the toolbox | Tasks page | – | `klopf toolbox <contact>` | `GET /api/toolbox?contact=` |
| May propose, diagnosis tools, maximum days | Contact page | – | `klopf contact tasks <c> on\|off`, `klopf contact diagnose <c> <tool>… \| --none`, `klopf contact max-days <c> <n>` | `PATCH /api/contacts/{id}` |
| The limit | Agents page | – | `klopf settings [--limit <n>]` | `GET`, `PUT /api/settings` |
| Daily summary | Notice | Printed | – | – |

`watch` is for deciding and for the emergency lock. Unlock, end and export are on the
pages and in the CLI, which work in the same SSH session.

### Operator

| Function | CLI | MCP |
| --- | --- | --- |
| Read the toolbox a contact keeps for me | `klopf task tools <contact>` | `klopf_task_tools` |
| Propose tools, a task, or both | `klopf task propose <contact> <file>` | `klopf_task_propose` |
| Amend a task | `klopf task amend <contact>/<task name> <file>` | `klopf_task_amend` |
| End a task | `klopf task end <contact>/<task name>` | `klopf_task_end` |
| Call an operation, wait for the answer | `klopf task call <contact>/<agent> <op> [param=value …]`; the diagnosis is `<contact>/diagnose` | `klopf_task_call` |
| My tasks at contacts and their states | – (not built: `klopf tasks --sent`, deferred) | – (not built: `klopf_tasks`, deferred) |
| My record of a task | – (not built: `klopf task show`, `export` for `<contact>/<name>`, deferred) | – |

A proposal held by "Ask me before anything is sent" is in `klopf held` and on Home, as
held messages are today.

### Docs

Each milestone updates, for what it adds:

| Document | What it must hold |
| --- | --- |
| `docs/reference.md` | Every command and option above, with the same words as its `--help` |
| `skills/klopf/SKILL.md` | The operator's side: every MCP tool with its CLI command, every answer and error code, every reason a proposal is refused, and what the dispatcher may do by itself |
| `skills/klopf/references/http-api.md` | Every endpoint above |
| `AGENTS.md` | What stays with the user |
| `README.md` | One section: what tasks are for, with the customer's and the operator's first steps |
| `CHANGELOG.md` | The changes, including the limit's new default |

**What stays with the user** (AGENTS.md and the skill say the same): on the customer's
side every decision in the table above, all of which no agent can make. On the operator's
side the dispatcher may, once its user set it up for this, read toolboxes, propose,
amend, end and call, and write programs into the folder `tools` that is already shared.
Sharing a folder, a contact's switches, holding switches and the limit stay with the user.

**Tests keep it so,** from T0 on:

- `tests/two_paths.rs` gains the rows of the operator table; every MCP tool has a row and
  the skill names each tool and command.
- Every CLI command and option from `klopf --help`, recursively, appears in
  `docs/reference.md`.
- Every error code of the answer table and every refusal reason appears in the skill.

### How requests travel

Decided in T1. Everything the operator sends to the customer's `tasks` (and later to
`diagnose` and to task agents) is an ordinary `message.send` whose text is one JSON
object with a `kind`: `task.propose`, `task.tools`, later `task.amend`, `task.end`,
`task.call`. The customer's Klopf reads a message to an agent it runs itself instead of
putting it into an inbox, records the request ID as seen, and answers with one reply from
that agent, `reply_to` set to the request: `{"kind": "task.answer", "state": ...}` with
`error` and `reason` for a refusal. The outbox delivers it with its retries: 7 days for
the answer to a proposal, 10 minutes for a toolbox. Klopf's own answers are not held by
"Ask me before anything is sent": they say what the person decided. On the operator's
side the answer to a proposal enters the sending agent's inbox; the answer to
`task.tools` stays out of every inbox, for the CLI or MCP call that waits for it. The
agent `tasks` answers a contact without the switch too, with `not_allowed`, so that the
operator learns why; every other agent Klopf runs stays hidden like any hidden agent.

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
- `proposals`: what a contact proposed, its state (`fetching`, `waiting`, `approved`,
  `declined`, `refused`, `expired`) and the refusal; `approvals` gains `kind` (`read` or
  `proposal`) so that a proposal waits under the same numbers as a read.
- `agents.kind`: `own`, or `klopf` for `tasks` and `diagnose`; `contacts.may_propose`.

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
10. Ben ends the task. Calls get `ended`; Anna's timeline shows every
   step, and the export holds both versions of `cert-renew.sh` with their approvals. A
   second task that Anna ends herself shows "Ended by you" in its timeline.

## Consistency of 0.3.0

An audit of 0.3.0 on Dec 10, 2026 compared the CLI, the MCP tools, the skill, the
reference, the README, AGENTS.md, the local HTTP API and the sentences in `text.rs`. Its
findings are acceptance criteria of this spec: each holds in 0.4.0, and a test keeps it
where a test can.

| # | Found in 0.3.0 | Holds in 0.4.0 |
| --- | --- | --- |
| C1 | The skill says `agent set … --on-message --from ben` only adds Ben; the code replaces the whole list | The skill, the error table and the reference say that `--from` names the whole list, and show how to keep the others. The CLI help says the same |
| C2 | Sharing a folder makes the agent visible to the contact; only the CLI's sentence says so | The skill, AGENTS.md and http-api.md say it, and http-api.md names `madeVisible` |
| C3 | `POST /invites`, `POST /link` and `GET /runs` are not marked as the user's in http-api.md | Marked, as the skill and AGENTS.md treat them |
| C4 | On a fresh computer every command says "Run `klopf daemon` first", the docs say `klopf setup` | The sentence says `klopf setup`, and the skill's error table has it |
| C5 | `klopf ask` prints "Asked." while the ask is only queued | It says the ask is on its way and how to see its state (`klopf request <id>`); the skill says so |
| C6 | MCP descriptions drift from the code: `klopf_list` leaves out `ask`, `klopf_status`'s parameter names only klopf_request, `expired` is missing from states, a fetch's status over MCP has no `kind` | Descriptions match the code; a fetch's status has `kind` on every path |
| C7 | The skill says no MCP tool reads the user's decisions; `klopf_shares` shows the user's own shares and paths | The skill says what `klopf_shares` shows, and that no tool changes it |
| C8 | "Continue" for a conversation exists only on a web page | `klopf continue <message-id>` and `POST /api/conversations/{id}/continue`, in the reference, http-api.md and the skill. With the limit, it allows as many again |
| C9 | `extend --agent`, `unshare --agent`, `agent runs --limit`, `service install --json`, `share --agent` and `agent add`'s on-message options are missing from the reference; the list of `--json` commands is incomplete | Covered by the reference test of "Every surface" |
| C10 | Smaller drift: `extend` revives an ended share without saying so; `ref_share` errors and "no such file" missing from the error table; the MCP deadline error names CLI forms; "Every CLI command exits with 1" has exceptions; at most 100 inbox items per call unsaid; "10 MiB" and "10 MB" mixed; AGENTS.md says `klopf status` names the data directory; the agent-name rule missing from `agent add --help`; `GET /status` without `version` and `GET /runs` without `limit` in http-api.md; "What stays with your user" shorter in AGENTS.md than in the skill | Each fixed where it drifts; the two lists of what stays with the user are the same list |

## Milestones

| | What | Done when |
| --- | --- | --- |
| T0 | The limit: the setting, Stage 3's brakes and sentences read it; the docs tests of "Every surface"; C1 to C10 | Default 60; the 61st start in an hour pauses a command; `klopf settings --limit 5` makes the 6th pause it, gives the notice and shows in Activity. The docs tests pass; each of C1 to C10 holds |
| T1 | Toolbox: rules, types, delivered programs, hashes, approval | Unit tests for every rule and type; a wrong hash and a changed program are refused |
| T2 | Calls: checking, running without a shell, answers | A test program records argv, env and stdin: only checked values arrive |
| T3 | Diagnosis | Steps 1, 2 and 8 of the acceptance test |
| T4 | Tasks: proposal, approval, ask each time, amendment, lock, end, export | Steps 3 to 10 |
| T4b | `klopf watch` | Steps 3, 4 and 8 decided in `watch` instead of Home; `watch` with a pipe as input refuses to start |
| T5 | Acceptance and the final audit | The test passes with two people. Then an audit like the one of 0.3.0, read-only and by someone who did not write the code, compares every surface of 0.4.0. It finds no gap and no contradiction, or each finding is fixed and the audit repeated. Only then 0.4.0 |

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
