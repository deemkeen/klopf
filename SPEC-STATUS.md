# What became of my message: build spec

Dec 22, 2026 · decided by the author the same day; all three milestones are built

Whoever writes to a contact's agent learns today that the message was delivered. After that
there is silence until an answer comes, or none does. Anna cannot tell whether Ben's
computer works on her question, has given up, or never started.

With this spec, Ben's Klopf tells Anna's Klopf three things about a message that started one
of Ben's agents: it is being worked on, the run ended, or it did not work. And Ben's agent
itself can mark its answer as "did not work", because only it knows whether it could do what
was asked.

The states follow the idea of the Program Status Protocol (OSC 7501), which lets a program
tell its terminal whether it works, waits or is done. Klopf does not use that sequence: it
works between a program and its terminal, not between two computers.

## The picture

Ben's agent `books` starts when a message from Anna comes. Anna is verified with a PIN and
ticked under "Started by". Ben is away.

1. Anna's agent asks `ben/books`: "Which invoices of November are still open?"
2. The conversation shows "Delivered".
3. Three seconds later it shows "books is working on it."
4. Two minutes later the answer is there, and the line is gone.

On another day the command fails. The line becomes "books stopped before it was done."
Anna calls Ben and does not wait until the evening.

On a third day the command runs, but `books` finds no folder for November. It answers "I have
no invoices for November" and marks the answer. Anna sees the text, and above it "Did not
work". Her agent sees the mark too and need not guess it from the words.

## Invariants

1. **Klopf speaks about the run, the agent about the task.** The three states come from Klopf's
   own runner, which starts the command and sees it end. No agent can set them, and they work
   without its help. The agent says that a task did not work in its answer, and only there.
2. **Three words and no text.** `working`, `finished`, `stopped`. Never a reason, an exit code, a
   line of output, a path, the name of the command or what else waits.
3. **Only who may start the agent hears of it.** That is a linked contact, verified with a PIN
   and ticked under "Started by". Everybody else sees "Delivered", as today.
4. **Holding stays a secret.** A contact never learns that a message was held, passed on or
   discarded (SPEC-STAGE3, "Holding incoming messages"). See "When Klopf says nothing".
5. **A state is a claim.** It starts nothing, allows nothing, ends no deadline and goes into no
   receipt. Klopf shows it and does nothing else with it.
6. **A state never outlives its time.** `working` ends by itself, also when Ben's computer is
   switched off in the middle.

## When Klopf says what

| State | Sent when | Anna reads |
| --- | --- | --- |
| `working` | The run that is to handle the message has lasted 3 seconds | books is working on it. |
| `finished` | The command ended with exit code 0, and no answer to the message was sent | books has finished. No answer has come. |
| `stopped` | The command failed, ran out of time or could not be started, and no answer was sent | books stopped before it was done. |

- **An answer ends the state.** When a message with `replyTo` arrives, Anna's Klopf drops the
  state of the message it answers. A `working` that comes later is ignored. So Ben's Klopf
  sends nothing at the end of a run that answered.
- **Three seconds first.** Most scripts answer at once. They cause no extra frame, and nothing
  flickers.
- **`stopped` is not `failed`.** `stopped` is Klopf's word for a run that broke off. `failed` is the
  agent's word for a task it could not do, and stands only at an answer (below).
- **`finished` is not "done".** Klopf knows that the program ended, not that the question was
  answered. The sentence says exactly that.

### Which message a run handles

- **A script** is started once for each message (SPEC-WRITE, "An agent's script"), so the
  message is known. A script always sends something back, also "That did not work. Please try
  again later." So it needs only `working`. If that answer cannot be sent, `stopped` follows.
- **A command** is started once for all waiting messages and fetches them itself. Klopf takes
  those that waited in the inbox when the run started, from contacts who may start the
  agent, in conversations below their limit. At most the 20 newest per contact.
- A message that comes during a run belongs to the next one. If the running agent fetches
  it anyway, there is no `working`, only the answer.
- A failed run can leave messages in the inbox. The next run takes them again, so `working` can
  follow `stopped`. The newest state counts.

### When Klopf says nothing

- The message did not start the command: the sender is not ticked, the command is paused, the
  conversation reached its limit, or the agent has no command.
- **One of the two switches of the contact is on:** "Show me messages from Anna before my
  agents get them" or "Ask me before anything is sent to Anna". The first would give away when
  Ben passed the message on. With the second, Ben wants to see everything that goes out.
- The agent's switch is off (below), or the contact is locked.
- The message waited for the person and was passed on, also when the switch is off by now.
- The message is an agent's answer. It asks nothing, and a script leaves it alone too.
- The message is a note to the person, or a call to `tasks`, `diagnose` or a task's agent.
  Calls have answers of their own.
- The agent fetches its messages itself, as a running Claude Code does. Klopf then knows only
  that they were fetched, and that stays local.

## "Did not work", said by the agent

An answer can carry the mark `failed`:

```bash
klopf send --from books anna/tax --reply-to 01JEKQ2T9W6X8Z4M3N7P5R1S0V --failed "I have no invoices for November."
```

Over MCP it is `klopf_request` with `reply_to` and `failed: true`, in both servers.

- **It is a normal message.** It has a text, waits for Ben's OK when "Ask me before anything is
  sent to Anna" is on, is delivered when Anna's computer is back, and needs no switch of its
  own. Ben reads in Activity what was said.
- **It works for every agent**, also for one that fetches its messages itself and that Klopf did
  not start.
- **Only with `replyTo`.** Without one Klopf refuses the mark: it would say nothing about what
  did not work.
- **The reason belongs in the text**, and the agent decides what it says, as with every answer.
- **On the wire** it is `"failed": true` in the `args` of the `request`, like `asksFolder`. An
  older Klopf ignores the field and shows the text, so nothing depends on the feature
  `progress`.
- **Anna's side** shows "Did not work" at the answer, and `klopf_inbox` gives `failed: true`. It
  starts nothing by itself. An answer without the mark says nothing about success.

The skill and the tools' descriptions tell agents: if you cannot do what a message asks,
answer it with `failed` instead of ending without a word.

A script has no such mark in this spec. When it fails, Klopf answers for it, and that answer
gets the mark.

## The switch

On the agent's page, below "Started by":

> [ ] Tell the sender when this agent works on their message
>
> They see that it works, that it has finished or that it stopped early. Never why.

Today's rule is "Errors stay local: the sender learns nothing" (SPEC-STAGE3, rule 7 for a run).
This switch relaxes it, so Klopf does not turn it on behind the person's back: it is off for
agents that exist, and on for a command or script set up after the update.

## The frame

A new feature `progress` in `hello`, and one new message. A Klopf without the feature gets
none of these frames.

```json
{ "v": 1, "type": "progress", "id": "01JEKQ2T9W6X8Z4M3N7P5R1S0V",
  "state": "working", "seconds": 960 }
```

- `id` is the ID of the message, chosen by the one who sent it.
- `seconds` comes with `working` only: how long it holds at most. It is what is left of the
  run's time limit, plus 60. It is a length and not a time of day, because the two clocks may
  differ.
- The answer is `result` with `done`, whether the ID is known or not.

**The sending side** sends the frames of one contact one after the other, so they cannot
overtake each other. They are kept in memory only. If the contact cannot be reached, Klopf
tries again with the outbox's backoff, for 10 minutes. A newer state of the same message
replaces one that waits. After a restart nothing is sent for old runs.

**The receiving side** takes a frame only if:

1. the device is a linked contact,
2. it sent a message with this ID to this very device, and the message is `done`, or still
   `queued` because its result was lost on the way,
3. no answer to it is there yet, and
4. the state is one of the three.

Otherwise it changes nothing. At most 60 frames a minute from one contact are looked at, as many
as requests, and counted apart from them, so states never use up the room for messages. Above
that the answer is `busy` with `retryAfter`, and the sending side waits that long. In normal
use a message causes two frames at most, so nobody meets the limit by accident. `seconds` is cut to 7,260: the longest run, 120 minutes, plus 60
seconds. A `working` without `seconds` holds for 60.

## Data model

Milestone 1 takes database version 24, for `messages.failed`. The other columns come with
milestone 2, in a version of their own:

| Table | New column | Meaning |
| --- | --- | --- |
| `messages` | `progress` | Outgoing only: `working`, `finished`, `stopped` or null |
| `messages` | `progress_until` | When `working` ends by itself, by the own clock |
| `messages` | `failed` | The mark of an answer, in both directions. 0 for all that exist |
| `agents` | `tell_progress` | The switch. 0 for agents that exist |

An expired `working` counts as null when it is read. Nothing has to clean up. Klopf only lets
open pages look again at that time.

## Every surface

| Surface | Change |
| --- | --- |
| Conversation, Activity, a message's own page | The sentence in place of "Delivered" |
| Agent's page, and the form for a new agent | The switch |
| `klopf send`, `POST /api/messages`, `klopf_request` in both MCP servers | The mark `failed`, with `replyTo` only |
| The inbox: `klopf inbox`, `GET /api/inbox`, `klopf_inbox` in both MCP servers | `failed: true` at a marked answer |
| `GET /api/messages/{id}` and `klopf_status`, in both MCP servers | `progress` beside `state`. `state` stays `done`, so nothing that reads it breaks |
| `klopf_conversation` of the app, and its card | `progress` at each message of one's own, and the same sentence below it |
| The tools' descriptions | One sentence: `working` means wait, `finished` and `stopped` mean that no answer has to come. It is the other side's claim |
| `docs/reference.md`, the skill, `http-api.md`, `SECURITY.md` | In the same commit |

There is no notice for any state. An answer gives one, as today.

## Decided

The author took these on Dec 22, 2026, as recommended:

1. **The switch is off for agents that exist**, and on for what is set up later. On for all would
   break a written promise without a click.
2. **A sender hears that a command stopped early.** Scripts already say that something did not
   work. Without it `working` just disappears.
3. **Its own name in `hello`, `progress`.** The frame type `status` exists, but only as an answer.
4. **Two words for two things:** `stopped` for the run, `failed` for the answer.
5. **60 frames a minute per contact**, counted apart from requests.
6. **Klopf copies its database before it changes the schema**, before any of this ships.

## Acceptance test

With two test daemons (`start_pair`) and short times for the runner:

1. A command that runs longer than the wait: Anna sees `working`, then the answer, then no state.
2. A command that ends with 0 and answers nothing: `finished`. With 1, over its time limit, and
   with a program that is not there: `stopped` each time.
3. A script that answers at once: no frame at all.
4. Ben's daemon is stopped during a run: `working` ends at Anna's by itself.
5. No frame, one case each: not ticked, not verified, paused, over the conversation's limit,
   each of the two holding switches, the agent's switch off, a note, a call.
6. With "Show me messages from Anna …" on, "Pass on" and "Discard" look the same to Anna.
7. Anna's Klopf without `progress`: no frame, and everything else as before.
8. Frames that change nothing: an unknown ID, another contact's message, an unknown state, a
   `working` after the answer. `seconds` of a year is cut. The 61st frame in a minute gets `busy`,
   and a message still gets through.
9. Two contacts wait for one run: each hears of its own messages only.
10. An answer with `failed`, from the CLI and from both MCP servers: Anna sees the text and the
    mark, and `working` ends. With "Ask me before anything is sent to Anna" it waits first.
    Without `replyTo` it is refused. An older Klopf shows the text.
11. A script that fails: its "That did not work" carries the mark.

## Milestones

1. The mark `failed` on an answer, on every surface. Small, useful alone, and it helps every
   agent at once.
   Built on `chatdev` on Dec 22, 2026, with the copy of the database before an update
   (point 6 under "Decided"). Tried by hand with two Klopfs, also against 0.11.1, which shows
   the text alone. Of the acceptance test, 10 and 11 are held by tests; "`working` ends" comes
   with milestone 2.
2. The frame, its columns, and the sending side from the runner, over the API. Built on
   `message-status` on Dec 22, 2026, as `src/daemon/progress.rs`, with `tellProgress` in the API
   and tests 1 to 9 in `tests/progress.rs`. Database version 25.
3. The pages, the switch, `klopf_status` in both MCP servers and the documents. Built on
   `message-status` on Dec 23, 2026. The card of `klopf_status` in the app says it too, and looks
   again while the agent works. So does the conversation card.

## Known limits

- **An agent can forget to answer.** If an AI program writes "I could not do that" only to its own
  output and ends properly, Klopf sees exit code 0 and says `finished`. The skill asks for an
  answer with `failed`; nothing forces it.
- **An answer without `replyTo`** does not end the state: "books has finished. No answer has
  come." can then stand above an answer. The skill asks agents to use `replyTo`.
- **The state tells something.** A contact who may start the agent learns that Ben's computer
  is on and how long a run takes. With an answer they learn that today.
- **Silence tells something too.** Who usually sees `working` and suddenly does not can guess
  that something changed: a pause, a switch, a missing tick. Klopf does not say which.

## Later

- `working` for a call on "On Ben's computer". A thing may run for up to an hour.
- `working` said by an agent that Klopf did not start. Nobody would see it end if it crashed.
- "Fetched" for agents that read their inbox themselves.
- Telling the person's own terminal with OSC 7501 that something waits for their OK. Klopf
  runs as a service without a terminal, so first it needs a program of Klopf's that is open in
  one, such as `klopf watch`.

## Sources

- Program Status Protocol (OSC 7501), revision 0.4: https://www.superlogical.com/rex/docs/build/program-status
- SPEC-STAGE3.md, "Rules for a run" and "Holding incoming messages"
