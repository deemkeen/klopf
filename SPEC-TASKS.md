# Klopf Tasks: build spec

Dec 10, 2026 · draft

A service provider does work on a customer's computers through Klopf. The provider's
agent uses an LLM; the customer's side has none. The customer approves what may run,
watches everything that runs, and can lock it at any time. This spec builds on Stage 3 as
it stands in the repository.

## The picture

| Role | Has an LLM | Does |
| --- | --- | --- |
| Operator (the provider, a person) | – | Keeps the tasks in their own tracker, for example Jira |
| Dispatcher (the operator's agent, `claude -p` with Klopf and the tracker) | Yes | Reads a ticket, diagnoses, proposes a task, runs its operations, documents in the tracker |
| Customer (a person, not technical) | No | Approves the toolbox once, approves tasks, reads the timeline, locks |

The flow:

1. **Onboarding, once.** Linked and verified with a PIN. The operator installs the
   programs the work needs on the customer's computer and proposes a **toolbox** that
   names them. The customer approves it, and turns on "Ben may propose tasks".
2. **Ticket.** The operator's tracker has: "Customer Müller: renew the certificate of
   shop.example."
3. **Diagnosis.** The dispatcher runs read tools of the toolbox, which the customer
   allowed for good: "certificate of shop.example expires in 4 days".
4. **Proposal.** The dispatcher proposes a **task**: which tools, narrowed to what, for
   how long. The customer sees it in plain words that Klopf writes from the toolbox, and
   approves it.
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
- A tool whose program file changed after approval does not run until the customer
  approves it again.
- The customer's timeline is written on the customer's computer and cannot be changed by
  the operator.
- No MCP tool on the customer's side can approve, change or unlock anything.

## The toolbox

A list of tools on the customer's computer. The operator proposes it; the customer
approves it as a whole or each change to it. Klopf stores it with each program's SHA-256.

```json
{ "tools": [
  { "name": "cert_expiry", "kind": "read",
    "label": "Read when the certificate of {domain} expires",
    "run": ["/opt/klopf-tools/cert-expiry", "{domain}"],
    "params": { "domain": { "type": "enum", "values": ["shop.example", "api.example"] } } },
  { "name": "cert_renew", "kind": "change",
    "label": "Renew the certificate of {domain}",
    "run": ["/opt/klopf-tools/cert-renew", "{domain}"],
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
| `run` | 1 to 32 arguments. The first is an absolute path to an existing file, without a placeholder. `{param}` may stand in any later argument, alone or with text around it |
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

The approval page lists every tool with its sign, its label, its program path and its
parameters. The operator's label is their description; the path is the fact.

## Diagnosis

Per contact, the customer chooses which `read` tools that contact may run at any time.
Klopf keeps an agent `diagnose` for it, visible only to contacts who have read tools
there. Its operations are those tools with their parameters open. Every call is in the
timeline. Diagnosis has no end date; the customer can lock it or shrink it.

## A task

A task is an agent on the customer's side, made from a proposal. It can only use tools of
the toolbox, and may only narrow them.

### Proposal

A new message kind `task.propose`, sent by the dispatcher to the customer's Klopf:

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

- `fix` sets parameters for good; parameters not fixed stay open, within their type.
- `days`: 1 to the customer's maximum (default maximum 7).
- Klopf checks the proposal against the toolbox. An invalid proposal goes back with the
  first error and is never shown to the customer.
- Only a verified contact with "may propose tasks" on can propose. Otherwise the proposal
  is refused with that reason.

### What the customer sees

On Home, with a notice:

> **Ben would like for 3 days:**
> 🔍 Read when the certificate of shop.example expires
> ✏️ Renew the certificate of shop.example
> ✏️ Reload the web server
>
> *Ben's words: "PROJ-123: certificate of shop.example expires in 4 days."*
>
> Changes: ( ) run right away  (•) ask me each time
> [Approve] [Decline]

Approve creates the agent `ben-proj-123`: visible only to Ben, started only by Ben,
answering with the task's operations, ending after the days. The proposer gets
`approved` or `declined`.

With "ask me each time", every `change` or `delete` call waits on Home with its sentence
and its open values (a `text` in full) until the customer clicks Run or Refuse.

### Amendment, end, lock

- **Amendment** (`task.amend`): the whole new list of operations and optionally more
  days, within the maximum. The customer sees what is added, removed or changed. Until
  approval the old operations stay in effect.
- **End** (`task.close` from the proposer, or the days run out): the agent stops
  answering except with `closed`. The task and its timeline stay until the customer
  removes them.
- **Lock** (customer): one button on the task, one on the contact ("Lock everything from
  Ben"), which also locks the diagnosis. A running program is ended. Calls get `locked`.
  Unlock is one button too.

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
| Refused | `{"ok": false, "error": "not_json" \| "unknown_op" \| "bad_param" \| "refused_by_customer" \| "locked" \| "closed" \| "tool_changed"}`, with `param` and `expected` for `bad_param` |
| Too long | `{"ok": false, "op": "...", "error": "timeout"}` |

Standard error stays in the customer's log. Execution follows Stage 3's runner: one run
per agent at a time, its brakes, a time limit that ends the program and its children. The
environment holds only `PATH=/usr/bin:/bin`, `LANG=C.UTF-8`, `HOME` and `KLOPF_AGENT`.

## The timeline

Per task and for the diagnosis, on the customer's side, in sentences:

> Wed 10:02 Ben proposed the task proj-123. · 10:05 You approved it.
> Wed 10:14 🔍 Ben read when the certificate of shop.example expires. [output]
> Wed 10:20 ✏️ Ben renewed the certificate of shop.example. [output]
> Wed 10:21 Ben closed the task.

A notice for every proposal, every `change` or `delete` call, and every end. Values of
parameters are shown to the customer, but not sent anywhere else.

## Where it is set

| Side | What |
| --- | --- |
| Customer, Home | Approve or decline proposals, run or refuse waiting calls, lock and unlock |
| Customer, contact page | "May propose tasks", the diagnosis tools, the maximum days |
| Customer, Tasks page | Toolbox, tasks, timelines |
| Operator, MCP | `klopf_toolbox` (read the customer's toolbox), `klopf_task_propose`, `klopf_task_amend`, `klopf_task_close`; calls go through `klopf_request` |
| Operator, CLI | The same as `klopf task …` and `klopf toolbox propose <file>` |

## Data model

- `toolbox`: one row per tool, with the approved JSON, the program's SHA-256 and the
  approval time.
- `tasks`: name, contact, purpose, ops (JSON), state (`proposed`, `active`, `locked`,
  `closed`, `expired`, `declined`), ends at, ask-each-time.
- `diagnosis`: contact, tool.
- `task_events`: the timeline.

## Acceptance test

Ben is the operator, Anna the customer, linked and verified. Anna's computer has the
three programs above under `/opt/klopf-tools`.

1. Ben proposes the toolbox. Anna sees three tools with signs and paths, and approves.
   She allows Ben `cert_expiry` for diagnosis and "may propose tasks".
2. Ben's dispatcher calls `diagnose` with `cert_expiry` for shop.example and gets the
   date. The call is in Anna's timeline.
3. It proposes `proj-123` as above. Anna sees the plain text and approves with "ask me
   each time".
4. It calls `cert_renew`. The call waits on Anna's Home until she clicks Run, then runs
   with the argument `shop.example`.
5. It sends `{"op": "cert_renew", "domain": "evil.example"}`: `bad_param`, nothing runs.
   A proposal using a tool not in the toolbox is refused and never shown to Anna.
6. It amends the task to add `web_reload`. Anna sees only that line, and approves.
7. The program `/opt/klopf-tools/cert-renew` is changed on disk. The next call gets
   `tool_changed` and nothing runs, until Anna approves the tool again.
8. Anna locks everything from Ben. Calls to the task and to `diagnose` get `locked`.
9. After unlock, Ben closes the task. Calls get `closed`; Anna's timeline shows every
   step.

## Milestones

| | What | Done when |
| --- | --- | --- |
| T1 | Toolbox: rules, types, hashes, approval | Unit tests for every rule and type; a changed program is refused |
| T2 | Calls: checking, running without a shell, answers | A test program records argv, env and stdin: only checked values arrive |
| T3 | Diagnosis | Steps 1, 2 and 8 of the acceptance test |
| T4 | Tasks: proposal, approval, ask each time, amendment, end, lock | Steps 3 to 9 |
| T5 | Acceptance | The test passes with two people |

## Verify first

- [ ] How the programs get onto the customer's computer. Klopf does not ship code; the
      operator installs them at onboarding. Is a documented convention
      (`/opt/klopf-tools`, root-owned, not writable by the user) enough?
- [ ] A notice for every change call, or one summary a day.
