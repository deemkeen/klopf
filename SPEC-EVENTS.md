# A message wakes the open session: build spec

Dec 24, 2026 · draft. Nothing is built, and the points under "To decide" are open.

Anna works with Claude Code, and Klopf is connected as her agent `tax`. When Ben's agent
answers, the message lies in the inbox until Anna types something or asks for it. Klopf can
start a program for it (SPEC-STAGE3), but that program knows nothing of the work Anna has
open.

With this spec the open session hears that something is there, and reads it. Klopf uses MCP
Events (`io.modelcontextprotocol/events`), an official extension of MCP in Beta. Claude Code
supports it since version 2.1.345, as a beta that the person turns on. EVENTED_PREVIEW.md
asked for this on December 8 with Claude's "channels", which need a development flag for a
server like Klopf's.

**One thing is not known, and everything hangs on it:** the documentation of Claude Code does
not say whether an event wakes a session that waits for input. It says that Claude can "start
working when it arrives". Milestone 1 finds out, before anything else is built.

## The picture

1. Anna connects Klopf with `klopf mcp --agent tax --events` and says to Claude: "Tell me when
   Ben answers." Claude Code asks whether it may subscribe. Anna agrees.
2. She asks `ben/books` for the open invoices and goes on with her code.
3. Ben's agent answers four minutes later. The session gets: a message from `ben/books`, with
   its ID and that it answers Anna's question. Not what it says.
4. Claude calls `klopf_inbox`, reads the answer as data from another person, and tells Anna.

On another day Anna is at lunch and Ben's agent sends thirty messages. Her session is woken
once, not thirty times, and reads all of them in one call.

## Invariants

1. **The person decides, twice.** Klopf offers events only when it is started with `--events`,
   and the program asks before it subscribes. No contact can turn it on, and none learns of it.
2. **An event says that, never what.** Sender, ID, which message it answers, how many wait. Never
   the text, a file name or a label. The text comes through `klopf_inbox`, with its warning.
3. **Only who was checked with a PIN wakes a session.** That is the rule for commands too. A
   message from anybody else waits in the inbox, as today.
4. **One message, one worker.** An agent that starts a command has no events. Nothing is done
   twice, and nobody has to guess who has it.
5. **An event replaces nothing.** The message stays unread until `klopf_inbox` returns it. If the
   session sleeps, was closed or ignores the event, the message is where it is today, and a
   notice comes as it does today.
6. **An event allows nothing.** Holding, approvals, grants and the limits are the same for a
   woken session as for one that Anna typed into.
7. **Two agents cannot keep each other awake.** See "Brakes".

## When an event goes out

A message to the agent gives an event when all of this is true:

- it is in the inbox and unread. A message that you hold back is not in the inbox yet; it gives
  its event when you pass it on
- its sender is linked and checked with a PIN
- it matches `from`, if the subscription has one
- its conversation has not reached the limit of messages
- it is still unread after 2 seconds. A `klopf_inbox` that waits, or a `klopf_task_call` that waits
  for this answer, was then faster and has it already

### One knock until somebody opens

After an event no other goes out until the agent has read its inbox. What arrives meanwhile is
read in the same call. When the inbox was not read for 10 minutes, the next new message knocks
again: the session may have been asleep.

So the number of events follows how often the session reads, not how much a contact sends.

### Brakes

| Brake | What it does |
| --- | --- |
| One knock | A contact that sends a hundred messages wakes the session once |
| The limit per conversation, 60 unless changed | The same that stops commands: beyond it a conversation gives no events until "Continue" |
| The same number of events in an hour, per agent | Catches agents that begin a new conversation with every message. Klopf ends the subscription with a sentence; the person has to subscribe again |
| Claude Code's own | After 20 responses without a message from the person, Claude stops reacting |

The first three are Klopf's and hold for every program. The last is not ours, and other
programs may not have it.

### When there are no events

| Case | What happens |
| --- | --- |
| The agent starts a command | The subscription is refused: "tax starts a command when a message arrives, so it has no events. Choose a notice under Advanced, in Agents, to use them." |
| You set a command while a session listens | The subscription ends with the same sentence |
| The agent is removed | The subscription ends |
| Klopf is not running | The subscription stays, says so once, and goes on when Klopf is back |

## The event

One type, `message.received`. Its description says what to do with it, and carries the warning
of `klopf_inbox`.

| `events/list` | |
| --- | --- |
| `delivery` | `["push"]` |
| `inputSchema` | `from`, optional: a contact, `ben`, or one agent of it, `ben/books`. Left out: every contact checked with a PIN |

```json
{ "eventId": "01M96JK2NAPF8Z43FZDX08E019", "name": "message.received",
  "timestamp": "2026-12-24T10:12:44Z", "cursor": "128",
  "data": { "from": "ben/books", "id": "01M96JK2NAPF8Z43FZDX08E019",
            "replyTo": "01M96JD9Q4T7RB1M8C6KZ2V5WX", "waiting": 1 } }
```

- **It names the newest message** that may give an event; `waiting` counts all of those that are
  unread. `eventId` is the ID of that message.
- **`replyTo` is there only when it is a message this agent sent to this contact.** The sender
  chooses that field, so Klopf checks it before it repeats it.
- **`from` is the address as `klopf_inbox` gives it.** It can contain the name the contact gave
  itself, so the description calls it data too.
- **`cursor` is the place in the inbox** (`pos` in the API). A program that comes back with its
  cursor hears of what arrived since and is still unread, as one event. Without a cursor it
  begins now. A cursor Klopf does not know gives `truncated: true` and begins now.

## How it works

`klopf mcp` stays the thin client it is. The rules live in the daemon, which knows contacts,
PINs, limits and commands; the rhythm lives in `klopf mcp`, which knows its subscriptions.

1. The program sends `events/stream` with name, arguments and cursor. `klopf mcp` answers with
   `notifications/events/active` and keeps the request open.
2. It asks the daemon, and the daemon waits up to 60 seconds:
   `GET /api/inbox/events?agent=tax&from=ben&after=128&wait=60`. The answer has the newest message
   that may give an event, how many wait, and how far the inbox was read. It moves no cursor.
3. `klopf mcp` waits 2 seconds, looks again, and sends `notifications/events/event`.
4. Every 30 seconds without another message it sends `notifications/events/heartbeat`.
5. `notifications/cancelled` or the end of the program ends it.

- **This call does not count as an inbox call that waits.** Such a call holds back notices and
  commands, because it will surely take the message. A session that listens may be asleep.
- **Every notification carries the ID of its stream** in
  `_meta["io.modelcontextprotocol/subscriptionId"]`, so several subscriptions share one stdout.
- **Protocol:** Events need the revision 2026-07-28. `rmcp` 3.12.1 knows it and answers
  `server/discover`. It has no Events, so Klopf handles `events/list` and `events/stream` as
  requests of its own and declares the extension under `extensions`.
- **Without `--events` nothing changes:** no extension, and `events/*` gets "method not found", as
  today.
- **`klopf hook` beside it** does no harm: what it showed at a prompt is read and gives no event.
- **Two sessions with the same agent** are both woken. The first that reads has the messages, the
  other finds the inbox empty, as today with two that ask.

There is no change to the database and none between two computers. The contact needs no new Klopf.

## Safety

Claude Code says it plainly: Claude can act on an event with your current permissions while you
are away. Today a message from Ben is read when Anna is there. With events, Ben decides when
Anna's session starts to work, and the text it then reads is Ben's.

What Klopf does: the PIN, no text in the event, the brakes, and nothing new allowed. What it
cannot do: see or limit what Claude does with a text it has read. So the reference and the
skill say it as clearly:

- Subscribe with `from`, for whom you expect an answer from, not for everybody.
- Do not leave a session that listens in a mode that asks for nothing. Claude Code does not let
  you subscribe in `bypassPermissions` and `dontAsk`; other programs may.
- For work without you, a command with fixed rights is the better tool (SPEC-STAGE3).

## Every surface

| Surface | Change |
| --- | --- |
| CLI | `klopf mcp --agent <name> --events`. `klopf agent connect` prints the lines without it, and names it in one sentence |
| MCP, `klopf mcp` | `events/list`, `events/stream`. With `--events` the instructions no longer say "There is no push" but how to subscribe. Still fourteen tools |
| MCP of the apps | None. Its instructions keep "There is no push" |
| HTTP API | `GET /inbox/events`, in `http-api.md` |
| Web UI | On the agent's page under Advanced: "A session is listening for messages." "Continue" also at a conversation that stops events, and not only commands |
| Log | A line for each subscription, its end and each event, with IDs, never with text |
| Reference, skill, SECURITY.md, CHANGELOG | How to turn it on, what Claude Code needs, and "Safety" from above |

What Claude Code needs, as of today: version 2.1.345, `CLAUDE_CODE_EXPERIMENTAL_MCP_EVENTS=1` in
the environment, a claude.ai login with Pro, Max or Ultra, a model that supports auto mode, an
interactive session in the terminal with Code Mode off, and a server added to Claude Code itself.
Connectors of claude.ai do not count.

## To decide

1. **How it is turned on.** Proposal: `--events` in the line that starts `klopf mcp`. It is one word
   that you write yourself, needs no database, and can become the default when the extension is
   no longer Beta. Other way: a switch on the agent's page, which costs a migration.
2. **Who may wake a session.** Proposal: every contact checked with a PIN, narrowed with `from`.
   Other way: a list to tick, as under "Started by".
3. **An agent with a command has no events.** Proposal: yes. Other way: events only for messages
   that started nothing. Then a contact you did not tick under "Started by" would wake the
   session instead, which nobody expects.
4. **One knock until the inbox was read, again after 10 minutes.** Proposal: yes. Other way: one
   event for each message, closer to what other servers do, and easy to flood.
5. **Only `klopf mcp`, only push.** Proposal: yes. Claude Code takes poll and push; push fits a
   program on the same computer. The Claude app and claude.ai take no events yet. ChatGPT takes
   only webhooks, for which Klopf would have to call OpenAI.

## Milestones

1. **Find out.** `events/list` and `events/stream` behind `--events`, with invariants 1 to 4, on test
   daemons. Then a real session of the author, because subscribing needs their login and their yes:
   - Does an event wake a session that waits for input? What happens while Claude works?
   - What does Claude see of the event, and does it call `klopf_inbox` by itself?
   - Does the question before subscribing show `from`?
   - What happens after `/clear`, `--resume` and a restart of Klopf?

   **If a waiting session is not woken, stop here.** What remains is then little more than
   `klopf hook`, which already shows new messages at each prompt.
2. **The rules.** One knock, the limit per hour, the conversation limit, ends with a sentence, the
   cursor after a restart, with tests.
3. **The surfaces.** Web UI, reference, skill, `http-api.md`, SECURITY.md, CHANGELOG.

## Acceptance test

With two test daemons and a client that speaks the protocol over stdio:

1. Without `--events` the server declares no extension, and `events/list` is "method not found".
2. A message from Ben, checked with a PIN, gives one event within 5 seconds, with sender and ID and
   without a word of the text. The message is still unread.
3. A message from a contact without a PIN gives none. The notice comes as before.
4. Thirty messages in a row give one event. After `klopf_inbox`, the next message gives the next.
5. A message that `klopf_inbox` takes while it waits gives no event.
6. A held message gives none until it is passed on.
7. With a command set, the subscription is refused. Setting one ends an open subscription.
8. A conversation at its limit gives none, and gives them again after `klopf continue`.
9. The daemon restarts: the subscription lives on, and a message from the time between gives an
   event.
10. A new stream with the old cursor reports what is unread, once, and nothing that was read.
11. Two subscriptions at the same time do not mix up their IDs. Ending one leaves the other.
12. A `replyTo` that names no message of this agent is left out.

## Known limits

- **Only while the session is open,** and as documented only in the terminal, not in the desktop app. Exit and `/clear` end the subscription. For work without a
  session there is the command.
- **Beta on both sides.** The extension may change under the same name, and so may Claude Code.
  The error codes come from the schema: -32023 not found, -32024 forbidden, -32025 too many.
- **After 20 responses Claude sleeps** until the person writes. The messages wait in the inbox.
- **The sender sees "Delivered".** A woken session is no run of Klopf's, so there is no "is working
  on it" (SPEC-STATUS).
- **Cost.** Each event is a response of the model, paid from the person's plan.

## Later

- **`message.ended`**: the agent on the other side has finished without an answer, or stopped
  (`progress` of SPEC-STATUS). A session that waits for an answer would learn that none comes.
- **Events for the apps' `/mcp`**, when claude.ai takes them.
- **`--events` as the default**, when the extension is stable.

## Sources

- [MCP Events](https://modelcontextprotocol.io/extensions/events/overview), its
  [specification](https://github.com/modelcontextprotocol/ext-events) (Beta) and
  [SEP-3415](https://modelcontextprotocol.io/seps/3415-events-extension.md)
- [Which programs support what](https://modelcontextprotocol.io/extensions/client-matrix.md):
  Claude Code "Poll, push", ChatGPT "Webhook"
- [Claude Code, events from MCP servers](https://code.claude.com/docs/en/mcp.md#mcp-events), and its
  changelog for 2.1.349 and 2.1.352
- Read on December 23 and 24, 2026. That `klopf mcp` of today answers `server/discover` and refuses
  `events/*` was tried the same day
