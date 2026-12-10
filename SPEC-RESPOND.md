# Klopf Respond: build spec

Dec 10, 2026 · draft

Respond lets an agent answer messages without a language model. The person writes rules:
a list of operations, each a fixed program with typed parameters. A message asks for one
operation in JSON. Klopf checks the parameters, runs the program without a shell, and
sends its output back. Nothing else is possible.

It is for the side that may not or cannot run an LLM: a customer's SOC computer, a build
server, an ops host. The other side's agent forms the request and reads the answer. This
spec builds on Stage 3 as it stands in the repository.

## Goal and acceptance test

Respond is done when this script passes with two people on two computers. Ben and Anna
are linked and verified. Anna has an agent `logs`, Ben an agent `ir`.

1. Anna writes `rules.json` with one operation `logins` (parameters `ip`, type `ip`, and
   `hours`, type `int` from 1 to 168, default 24) and runs
   `klopf agent set logs --respond rules.json --from Ben`, then
   `klopf agent show logs --to Ben`.
2. Ben's agent sends `anna/logs` the text `{"op": "help"}`. The answer lists `logins`
   with its description and parameters.
3. Ben's agent sends `{"op": "logins", "ip": "203.0.113.7", "hours": 48}`. Anna's daemon
   runs the program once with the arguments `203.0.113.7` and `48`. Ben gets its output.
4. Ben's agent sends `{"op": "logins", "ip": "203.0.113.7; rm -rf /"}`. No program
   starts. Ben gets `bad_param` naming `ip`.
5. Ben's agent sends `hello` and `{"op": "shutdown"}`. No program starts. Ben gets
   `not_json` and `unknown_op` with the list of operations.
6. A third contact, to whom `logs` is visible but who is not chosen under "Started by",
   sends a valid request. No program starts, there is no answer, and Anna gets the notice
   that names the reason.
7. Anna changes one line in `rules.json` and runs the `agent set` again. Activity shows
   the change and she gets a notice. Changing the file alone changes nothing.
8. Anna turns on "Ask me before anything is sent to Ben". The next answer waits on Home
   until she clicks Send.
9. A program that prints 1 MiB is cut at the operation's limit, and the answer says so.
   A program that runs past its timeout is ended, and the answer says `timeout`.

Pass criteria:

- No shell ever reads a message, a parameter or a rule.
- The only parts of a message that reach a program are parameter values that passed their
  type check, each as one whole argument.
- A program is named by an absolute path and gets a cleared environment.
- The rules in effect are the ones stored in Klopf, never the file on disk.
- No MCP tool can read or change the rules.

## Scope and decisions

| In | Out (later or never) |
| --- | --- |
| A fourth level `respond` beside `nothing`, `notify` and `command` | Natural language: a request is JSON or it is refused |
| Operations with typed parameters, run without a shell | Chains of operations, conditions, loops: that is a program, and the person writes it |
| The answer as one message with the program's output | Answers as files. Later: output into a shared folder, answered with `--ref` |
| `help` answered by Klopf from the rules | Streaming output, progress messages |
| Rules imported from a JSON file and stored in Klopf | Editing rules on the Agents page. The page shows them |

Decisions:

- **A level, not a program.** `respond` is a level of the agent, like `command`. The
  runner, "Started by", the brakes, holding, notices and the change record all apply as
  they are. A separate `klopf respond` program started as a `command` would need its own
  way to know who may start it, and a change of its rules file would give no notice.
- **Rules are stored, not read.** `agent set --respond <file>` reads the file once,
  checks it and stores it. The stored rules are what runs. A change takes another
  `agent set` and is recorded and announced like a change of a command. Whoever can
  write the file cannot change what runs.
- **JSON for rules and requests.** `serde_json` is already a dependency; TOML would be a
  new one (see "Verify first"). An LLM on the other side writes JSON reliably.
- **Errors go to the sender.** Unlike a command, whose errors stay local, respond answers:
  a sender who got the format wrong needs to know why. What the program wrote to standard
  error stays local.

### Known limits

- **Not a sandbox.** The program runs with the person's rights. Respond decides which
  program runs with which arguments, not what the program does. The person chooses
  programs that only read, or that do exactly one safe thing.
- **The answer is text.** Up to the operation's `max_output`, at most 256 KiB, because it
  travels as a message.
- **Throughput.** The brakes of Stage 3 apply: 20 starts of the agent in an hour, 20
  messages in a conversation. Respond answers a few requests an hour, not a load.

## Rules

A rules file is one JSON object.

```json
{
  "description": "Read-only queries on the SOC log store.",
  "ops": [
    {
      "name": "logins",
      "description": "Logins from one IP address, grouped by account.",
      "run": ["/opt/soc/logins-by-ip", "{ip}", "--hours", "{hours}"],
      "params": {
        "ip": { "type": "ip" },
        "hours": { "type": "int", "min": 1, "max": 168, "default": 24 }
      },
      "timeout": 60,
      "max_output": 65536
    }
  ]
}
```

| Field | Rule | Default |
| --- | --- | --- |
| `description` | Text for `help`, at most 500 characters | Empty |
| `ops` | 1 to 32 operations, names unique | Required |
| `name` | Matches `[a-z][a-z0-9_]{0,31}`. `help` is taken | Required |
| `description` (op) | At most 500 characters | Empty |
| `run` | 1 to 32 arguments. The first is an absolute path to an existing file and contains no placeholder | Required |
| `params` | 0 to 16 parameters, names matching `[a-z][a-z0-9_]{0,31}` | None |
| `timeout` | Seconds, 1 up to the agent's minutes × 60 | 60 |
| `max_output` | Bytes of standard output in the answer, 1 to 262,144 | 16,384 |

**Placeholders.** `{name}` in an argument of `run` is replaced by the parameter's value.
An argument may hold text around it, such as `--ip={ip}`. Every parameter is used at least
once and every placeholder names a parameter; otherwise the rules are refused. `{{` and
`}}` stand for literal braces.

### Parameter types

| Type | Accepts | Options |
| --- | --- | --- |
| `int` | A JSON integer | `min`, `max`: both required |
| `enum` | A JSON string equal to one of `values` | `values`: 1 to 64 strings matching `[A-Za-z0-9._:/-]{1,64}`, none starting with `-` |
| `ip` | A JSON string that parses as an IPv4 or IPv6 address, written back in canonical form | None |
| `cidr` | An address, `/`, a prefix length that fits it | None |
| `date` | `YYYY-MM-DD`, a real date | None |
| `word` | A JSON string matching `[A-Za-z0-9._:-]`, not starting with `-` or `.` | `max_len`: 1 to 128, default 64 |

Every parameter may have `default`, which must itself pass the check. A parameter without
a default is required. There is no free text type: a value that may hold anything is
what this feature exists to avoid.

The value that goes into the argument is the checked, canonical form: `48`, not `048`;
`2001:db8::1`, not `2001:0DB8::0001`.

## A request and its answer

### Request

The text of a message is one JSON object: `"op"` and the parameters by name.
`{"op": "logins", "ip": "203.0.113.7"}`. At most 4 KiB. Fields that are not parameters
of the operation are refused, so a typo does not silently fall back to a default.

### Answer

Every request from a sender who may start the agent gets exactly one answer, sent as a
reply (`replyTo` set to the request's ID), as one JSON object:

| Case | Answer |
| --- | --- |
| Ran, exit code 0 | `{"ok": true, "op": "logins", "output": "...", "truncated": false}` |
| Ran, other exit code | `{"ok": false, "op": "logins", "error": "failed", "exit": 2, "output": "..."}` |
| Ran too long | `{"ok": false, "op": "logins", "error": "timeout"}` |
| Could not start the program | `{"ok": false, "op": "logins", "error": "not_started"}` |
| Text is not a JSON object | `{"ok": false, "error": "not_json"}` |
| Unknown operation | `{"ok": false, "error": "unknown_op", "ops": ["logins"]}` |
| A parameter is wrong, missing or unknown | `{"ok": false, "op": "logins", "error": "bad_param", "param": "ip", "expected": "an IPv4 or IPv6 address"}` |
| `{"op": "help"}` | `{"ok": true, "description": "...", "ops": [{"name", "description", "params": {...}}]}` |

`output` is standard output as UTF-8, invalid bytes replaced, cut at `max_output`.
Standard error and the exit details beyond the code go to `runs/<agent>.log` only.

## Rules for a respond run

The rules of Stage 3 hold, with these changes:

1. **It wakes like a command.** A message from a sender who may start the agent wakes it
   after 2 seconds; one run at a time; one more run for messages during a run.
2. **It reads the inbox itself.** The run takes the agent's new messages in order. A
   message from a sender who may not start it gets no answer and runs nothing. The inbox
   moves past it, as it does for any read; the message stays in Activity, and the person
   gets the notice of Stage 3 with its reason.
3. **One operation at a time.** Requests run one after another, at most 20 in one run.
   More wait for the next run.
4. **No shell, a clean environment.** The program is started directly with the
   arguments of `run`. Its environment holds only `PATH=/usr/bin:/bin`, `LANG=C.UTF-8`,
   `HOME` and `KLOPF_AGENT`. Standard input is empty. The working directory is the
   agent's folder.
5. **The timeout ends everything.** At `timeout` the program and everything it started
   are ended, as for a command.
6. **Records.** Every operation is a row in `runs` with the operation's name and its
   result: `ok`, `failed`, `timeout`, `not_started` or `refused` (for `not_json`,
   `unknown_op`, `bad_param`). The parameters are not stored: they may be sensitive.
7. **Holding applies.** With "Ask me before anything is sent" on, the answer waits on
   Home like any message of an own agent.

## Where it is set

| Where | How |
| --- | --- |
| CLI | `klopf agent add <name> --respond <rules.json>` and `klopf agent set <name> --respond <rules.json>`, with `--from`, `--cwd`, `--minutes` as for `--on-message` |
| CLI | `klopf agent rules <name>` prints the stored rules, `--json` as stored |
| Agents page | Level "Answer with rules". Shows each operation with its program, parameters and limits. A file upload replaces the rules; the page shows what changes before Save |
| HTTP API | `PUT /api/agents/<name>` with `onMessage: {"level": "respond", "rules": {...}}` |
| MCP | Nothing. No tool reads or changes the rules |

`agent set` refuses rules that break any rule above and names the first error with its
path, for example `ops[0].params.hours: "min" is missing.`

A change of the rules is an event like a change of a command: Activity shows "The rules of
logs were changed.", and the person gets the same sentence as a notice.

## Data model

- `agents.level` gains `respond`.
- `agents.rules`: the checked rules as JSON text, or null.
- `runs.op`: the operation's name, or null for a command run.

## Milestones

| Milestone | What | Done when |
| --- | --- | --- |
| R-1 Rules | Parsing and checking rules, the types, placeholders | Unit tests for every rule and type pass, including the refusals |
| R-2 Requests | Checking a request against rules, building arguments, the answers | Every row of the answer table has a test |
| R-3 Level | The runner runs operations, records them, sends answers | A test program records its arguments and environment; no message text reaches it except checked values |
| R-4 Setting | CLI, HTTP API, Agents page, notices, the change record | `agent set --respond` stores, `agent rules` prints, a change gives a notice |
| R-5 Acceptance | Fixes | The acceptance test passes with two people |

## Tests

- **Types:** for each type, values just inside and just outside its limits; `"48"` as a
  string for `int` is refused; `-1` for `word` is refused; `::ffff:1.2.3.4` is written
  back canonically.
- **Injection:** `;`, `|`, `$(...)`, backticks, newlines, a leading `-` and 10 KB of text
  in each string type are refused, and the test program never starts.
- **Arguments:** the test program writes its argv, environment and standard input to a
  file. Only `run` with checked values is there; the environment has the four variables.
- **Answers:** one answer per request, as a reply, in the order of the requests.
- **Senders:** a sender not under "Started by" gets no answer, and nothing runs.
- **Limits:** output past `max_output` is cut and says so; a timeout ends a program that
  started a child; the 21st request in one run waits for the next.
- **Change:** a changed file without `agent set` changes nothing; `agent set` with it
  gives the event and the notice.

## Verify first

- [ ] JSON or TOML for rules files. TOML is friendlier to write by hand but needs the
      `toml` crate, a new dependency.
- [ ] Whether `help` should also go into the agent's description, so `klopf_contacts`
      shows the operations before the first request.
- [ ] Whether an operation may be limited to some of the senders under "Started by"
      (`"from": ["Ben"]` per operation), or whether one agent per audience is enough.
- [ ] The name on the Agents page: "Answer with rules" or "Respond".
