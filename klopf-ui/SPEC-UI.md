# Klopf UI: build spec

Dec 11, 2026 · draft · written against Klopf 0.4.1, commit `b16876f`

The local web UI becomes a conversation. Each contact is one row in a side list and one
stream of messages; Klopf asks, and the person answers with a button. This spec changes how
the existing functions look and where they sit. It changes no protocol message, no
permission and no rule of what may run. The few things that go beyond a new look are listed
under "What is new beyond the look", each one separable.

The designs in this folder are the basis: `screens/` (plain HTML, one file per screen),
`png/` (the same as pictures) and `reference/portal.css` with `reference/components.html`
(every component, built with classes only).

## The picture

Three places, and nothing else on the surface:

| Place | What it is | Design |
| --- | --- | --- |
| The side list | Everyone the person works with, one row each, Klopf's own row on top | every screen |
| A conversation | Everything that happened with one contact, oldest first, with what waits at the end | 04, 05, 10, 11 |
| The sheet of a contact | What that contact may do, and the switches. Opened from the head of the conversation | 09 |

Klopf has a conversation of its own for what belongs to no contact: knocks, reminders, the
daily summary, the first start (07, 12). Two flows run inside a conversation as a sequence
of questions: linking (06) and sharing a folder (08).

Everything else that exists today (Agents, Activity, the settings, the on-message command)
moves behind one link "Advanced" at the foot of the side list. Those pages keep their
content and get the new colours and type, nothing more.

## Invariants

- **The security rules of `src/http/mod.rs` hold unchanged.** Same binding, same Host check,
  same token, same headers. The Content-Security-Policy stays
  `default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'`.
- **Only the account Klopf runs as is answered.** Every page carries the API token, so a
  connection is looked up before anything else sees its first request (`src/http/peer.rs`).
  Any other account gets 403 and "This Klopf belongs to another account on this computer." on
  every route, `/static` included: no page, no name, no count. A page never asks for a login
  instead.
- **No inline style and no inline script.** The CSP forbids both. Every rule lives in
  `static/app.css`, built from `reference/portal.css`. The files under `screens/` carry
  inline styles only because they come from a design canvas; never copy a `style="…"`
  into a page.
- **No request leaves the computer.** The two fonts are served from `/static`, embedded in
  the binary as the CSS and scripts are today. No Google Fonts link. They live in
  `src/http/static/fonts/`, because the published crate only holds `src/`;
  `docs/assets/fonts/` keeps its copy for the website.
- **Server-rendered, and every value through `html::esc`.** Names, device labels, purposes
  and file names come from other computers.
- **Every decision works without JavaScript.** A reply is a `<form>` with a button. The
  script only adds what it adds today: copying, saving a switch at once, refreshing the
  live part of a page.
- **Three voices, never mixed.**
  1. *Klopf* writes from approved data, in a white bubble with the Klopf mark.
  2. *The other side's own words* (a task's purpose, a message) sit in a tinted bubble
     under the line "Ben wrote".
  3. *The person's decisions* sit on the right in an ink bubble, with the label of the
     button they pressed.
- **A decision is always asked by Klopf.** A reply button never sits in or under the other
  side's bubble. Otherwise "just click Approve" in Ben's words would look like part of the
  approval.
- **What would run is on the card.** A tool's sentence and its sign are the other side's
  words. Under them every approval shows "runs:" with the command, each argument in a box of
  its own, and one line per parameter: for tools alone, for each thing a task may do (also
  one approved before), for a tool the proposal brings that no operation uses (listed apart,
  under "Ben would also like these tools, outside the task:"), and for what a change of a
  task adds. A character nobody can see is written as its number. A tool that
  goes away shows no command.
- **Free text never decides.** The note field (U6, U9) sends a message to the contact's person
  or one of their agents and nothing else: a typed "ok" approves nothing.
- **The marks show only what Klopf knows.** "reached 10:05" and "not reachable since 03:10"
  are facts Klopf has. "online" for a contact is not, and is not shown.
- **Every surface still agrees.** A sentence that also appears in the CLI or in `watch`
  stays one constant in `http/text.rs`. New sentences of this spec go there too, and the
  docs tests cover them.
- **The person never reads:** toolbox, diagnosis, amendment, operation, agent, proposal.
  See "Words".

## Tokens

Light is the drawn theme. Values and names are in `reference/portal.css`.

| Token | Value | Used for |
| --- | --- | --- |
| `--ground` | `#EEF0F4` | the page |
| `--panel` | `#FFFFFF` | cards, Klopf's bubbles, the selected row |
| `--sunk` | `#F5F6F9` | code, file names, the PIN |
| `--ink` | `#121722` | text, primary buttons, the person's bubbles |
| `--muted` | `#4A5468` | secondary text. 7.6:1 on white, 6.6:1 on the ground |
| `--look` | `#56B4E9` | someone looked or read. Always a circle |
| `--change` | `#E69F00` | someone changed something, or something waits. Always a square |
| `--refused` | `#CC79A7` | Klopf refused something. Always a square |
| `--lock` | `#F0E442` | the lock, and the one confirming button on an ink card |
| `--font` | Bricolage Grotesque, variable | all text |
| `--mono` | JetBrains Mono, variable | file names, programs, the PIN, times |

- The three logo colours carry meaning, and never alone: each has its own shape and icon.
- Accent colours are fills behind ink. They are never the colour of text.
- Compact, by the author's decision of 11 December 2026. Type sizes: 12 px caps for section
  labels, 13 to 14 px secondary, 15 px body, 16 px the title of a bubble, 18 to 22 px the
  title of a page.
- Spacing comes from one scale: 4, 8, 12, 16, 20, 24 px. Items of a conversation and its
  parts stand 12 px apart; panels have 16 by 20 px inside, 12 by 14 px on a phone. A label
  stands 6 px above its field, never beside it; the next label starts 16 px below. A field
  is sunk into its card. A list to choose from draws its own arrow; boxes and circles to
  tick are 20 px, in ink.
- Radius: 16 px cards and bubbles, 12 px rows, 10 px buttons and fields, full for reply
  pills. A bubble has one 5 px corner: bottom left for Klopf and the other side, bottom right
  for the person.
- Buttons and fields are one height: 38 px with a mouse, 44 px on a touch screen
  (`pointer: coarse`). Nothing one can click is lower than 36 px with a mouse or 44 px by
  touch, apart from the small Copy and Save buttons next to a field.
- Focus is a 3 px ring in `--look`, on every control.

The theme switch of today stays. Dark is not drawn; see "Verify first".

## Components

Each exists as a class in `reference/portal.css` and once in `reference/components.html`.

| Component | Class | Notes |
| --- | --- | --- |
| Frame | `.app`, `.side`, `.main` | A wrapping flex row. Under about 800 px the side list goes on top |
| Row of the side list | `.side-row` | A link. `aria-current="page"` marks the open one |
| Avatar | `.avatar` | The first letter of the name. `.avatar--own` (square) for one of the person's own computers, `.avatar--locked` |
| Reachability mark | `.mark--reached`, `.mark--unreachable` | Filled or hollow, with the words beside it |
| Badge | `.badge` | How many decisions wait in that conversation |
| Head of a conversation | `.head` | Name, one line of facts, the lock button, the shared folders |
| Day line, waiting line | `.day`, `.waits` | |
| Event line | `.event` with `.kind` | One line for something that only happened |
| Klopf's bubble | `.msg` + `.bubble` | Title, text, chips, parts |
| Their words | `.bubble--them` + `.bubble__who` | |
| The person's bubble | `.bubble--you` | |
| The sentence before an approval | `.bubble--warn` | Ink. Used only for that |
| Replies | `.replies` + `.pill` | A form. One primary pill at most, three pills at most |
| File card | `.filecard` | Name in mono, one line of facts |
| Parts | `.chip`, `.new`, `.code`, `.kv`, `.pin`, `.field`, `.check` | |
| Locked banner | `.locked` | |
| Sheet | `.sheet`, `.sheet-row`, `.sheet--ink` | The contact sheet |

## The side list

- **Rows:** Klopf first, always. Then every accepted contact. A pending knock is not a row;
  it is a message in Klopf's conversation.
- **Order below Klopf:** contacts with something waiting first, then by the time of the
  last event, newest first.
- **First line:** the nickname, else the name from their card.
- **Second line:** the device label from their card, then the mark's words. The designs
  show a role here ("Your IT service", "Your own computer") and a square avatar for the
  person's own computer. Klopf stores neither, so the build shows the device label and a
  round avatar for everyone. Never guess "own computer" from a name: a stranger can pick
  any name. See "Open decisions".
- **Third line:** the last event in that conversation as one short sentence, cut with an
  ellipsis.
- **Badge:** the number of open approvals of that contact: reads, proposals, changes,
  waiting calls. For Klopf's row: pending knocks plus shares ending within 3 days.
- **The mark and its words:**

  | Shown | When |
  | --- | --- |
  | filled, "reached 10:05" | the last exchange with that computer succeeded today |
  | filled, "reached 9 Dec" | it succeeded on an earlier day and nothing waits |
  | hollow, "not reachable since 03:10" | something of this computer is queued for them and the last try failed |
  | no mark, "locked by you" | the contact is locked |

- **Head of the list:** the logo, then "Anna · Office Mac · online" from the status Klopf
  already has ("Online. Others can reach this computer." / "Offline. Messages wait in the
  outbox.").
- **Foot:** "Link with someone new", then "Advanced".

## A conversation

The stream of one contact shows, oldest first, with a day line where the day changes:

| What happened | Shown as | Source today |
| --- | --- | --- |
| They ran a read tool, or fetched a file | event line, round blue | timeline of calls, receipts |
| They ran a change, after it ran | event line, square orange; what the program said below it in their tinted bubble | timeline of calls |
| Klopf refused a call | event line, square pink, with the reason in plain words | timeline of calls |
| The person locked, unlocked, approved, ended | event line, round ink | timeline |
| A read that needs the person's OK | Klopf's bubble with the file card, replies "Allow once", "Decline" | approvals |
| A task is proposed | Klopf's bubble, then the guided approval below | approvals |
| A change to a task is proposed | Klopf's bubble that shows only what is new, replies "Approve the change", "Decline" | approvals |
| A call waits ("ask me each time") | Klopf's bubble, replies "Run", "Refuse" | waiting calls |
| A task ended | Klopf's bubble with "Open the record" and "Export the record" | tasks |
| Their own words | tinted bubble under "Ben wrote" | a task's purpose |

Rules:

- **What waits is at the end,** below everything that happened, and a pill at the top says
  "1 decision waits for you below". With nothing open it says "Nothing waits for you".
- **After a decision,** the replies are gone. In their place stand the person's bubble with
  the label of the button, and Klopf's one sentence of confirmation.
- **Old days fold.** The page shows today and the last 7 days. "Earlier" loads more.
- **The live part** of the page refreshes as today (`data-live`, every 3 seconds). It must
  not move the scroll position, and must not replace a step the person is in the middle of.

### The guided approval of a task (04)

Four steps, each a page load with a `step` in the query. Nothing is stored before the last
one.

1. Klopf: who, for how long, one sentence on what. Chips: how many things change, how many
   programs come new, the end date. Replies: "Tell me more", "Not now".
2. Klopf lists each thing the task may do, with its sign and, for a new program, its line
   count and "Show the program". Then: "When Ben is ready to change something, what should
   happen?" Replies: "Ask me each time", "Run right away".
3. Klopf, in ink: "One thing before you decide. Klopf does not check what Ben's new
   program does. With your approval you say: I trust Ben with this." Replies:
   "Approve for 3 days", "Decline". A task that brings no program skips this sentence.
4. The POST that exists today approves, with `changes` set to `ask` or `now`.

"Not now" leaves the approval open; it expires as today.

## The screens

For each: what it is for, what it uses, and its states. `screens/all-states/` shows every
state of a screen at once, each under a line that names it.

### 04 A conversation with a provider

The stream as above, with a proposed task at the end. Uses: approvals, the timeline, task
export (`GET /tasks/{agent}/export`). The note field at the foot belongs to U6.

### 05 Files in a conversation

- The head shows the folders: "Carla may read" with one chip per share and its end date,
  "You may read" with the folders shared with the person. "Share a folder" starts 08.
- A read of a path marked `ask` is a decision with a file card.
- A fetch by the other side is an event line that ends with "Receipt saved." The words link
  to the receipt page that exists (`/receipts/{id}`).
- The lower half (Carla's message with a file, "Get the file", the person's own file
  pointer, the paper clip) belongs to U6.

### 06 Link with someone new

One question first: "Who has the invite: do you send one, or did someone send one to you?"

- **"I invite someone":** step 1 the invite with one button "Copy the invite" (the full
  string is never shown, as today's `copy_line`, except without the script: then Copy
  cannot work, and a closed field "Show it to copy by hand" holds it); step 2 the PIN in large mono digits with
  the sentence why it is told by phone. Then a waiting line until the other side has typed
  the PIN, then "You are linked with Dana · Studio laptop" and "Dana sees nothing on this
  computer yet: you decide what to share."
- **"I have an invite":** one field for the invite, one for the PIN, one button "Link".
- The portal always creates the invite with a PIN. An invite without one stays in the CLI.
- The dashed button "Demo: they typed the PIN" in the design is not part of the product.

Uses: `POST /invite`, `POST /link`, the PIN actions under `/contacts/{id}/…`.

### 07 Klopf's own conversation

- **The daily summary,** once a day, from yesterday's timeline: how often each contact
  looked, what was changed, how many files were fetched.
- **A knock:** "Someone knocks. They call themselves Dana · Studio laptop. Klopf cannot
  know yet whether that is true." Replies: "Open the door", "Not now", "Block". After
  opening, Klopf offers the PIN check: "Check with a PIN", "Later".
- **A share that ends within 3 days:** replies "30 more days", "Let it end".
- No note field. Below the stream: "Klopf does not read free text. It asks, and you answer
  with a button."

### 08 Share a folder, guided

Three questions, then a summary:

1. "Which folder should Carla be able to read?" The folder chooser of today.
2. "For how long?" 30 days, 90 days, until a date.
3. "Should Carla ask you before she reads some of the files?" No, or a list to tick.
4. Summary: folder, with whom, until when, what asks first. "Share", "Start over".

The label for the other side is made from the folder's name by today's rule and shown in
the summary. Sharing without an end date, and hiding files, stay on the Advanced page and
in the CLI. Uses: `GET` and `POST /contacts/{id}/share`.

### 09 The sheet of one contact

Four cards:

1. **What Ben may do.** "Look at any time": one tick box per read tool of the diagnosis.
   "Change things": the switch "Ben may propose tasks" with the longest length in days.
   "Read your folder": one row per share with "30 more days" and "Stop sharing".
2. **Files from Ben.** Where they land, how much of the quota is used, and the three
   accepted types.
3. **The record.** How many tasks, and a link to their records.
4. **If something feels wrong** (ink). "Lock everything from Ben" and "End the link with
   Ben".

The two hold switches ("Ask me before anything is sent to Ben", "Show me messages from Ben
before my agents get them") appear on this sheet only when the person has an agent of
their own.

### 10 A run and a change to a task

Two decisions in one stream: a waiting call with "Run" and "Refuse", and a change that
shows only the new part under the word "New", with "Everything else stays as you approved
it."

### 11 A locked contact, and unlocking

- A banner in ink under the head: "Everything from Tom is locked. No call runs and no
  proposal is taken."
- Unlocking takes two steps. Klopf first says what may run again: "Tom still has one task
  you approved: 'Website', until 20 December. After unlocking, it may run again." Then
  "Yes, unlock" or "No, keep it locked". With no open task the second step is skipped.

### 12 The first start

Klopf's conversation with nobody else in the list. Two questions (the person's name, the
computer's name), then "That is all" and the way to 06. Uses `POST /setup`.

## Words

| Today | In the portal |
| --- | --- |
| a proposal, a task proposal | "Ben would like to work on this computer for 3 days." |
| an amendment | "Ben would like to change the task …" |
| the diagnosis, read tools | "Look at any time" |
| a tool of kind read / change / delete | looks at / changes / deletes, with the round, square and warning mark |
| an operation, a call | "Ben is ready to: <label>" before, "Ben ran: <label>" after (decided before U0) |
| the toolbox | not named. Its tools appear where they are used |
| an agent of the other side | not named, the contact acts; except in notes to and from it (U9) |
| contact locked | "Everything from Tom is locked." |

Sentences that exist in `http/text.rs` are used as they are. New ones are the questions of
the guided flows, the knock sentence, the daily summary and the confirmations; they are
written out in the designs.

## What is new beyond the look

Each of these is more than a restyle. None changes the protocol.

| | What | Why it is needed | Size |
| --- | --- | --- | --- |
| N1 | A time "last reached" per contact, set on every successful exchange, and the time the first try of what is queued for them failed | The words of the reachability mark. Klopf stores neither today: the outbox keeps tries and the next try, not when the first one failed | two columns, set in the outbox |
| N2 | The daily summary as a stored message in Klopf's conversation | Klopf has no daily summary today, not even as a desktop notice | a query over yesterday's timeline, a daily trigger, and a table for Klopf's own messages |
| N3 | Approvals in steps (`step` in the query) | The guided approval and the two-step unlock | pages only |
| N4 | **The person's own mailbox** (U6) | Notes, "Get the file" and the paper clip need a sender. Every message and fetch in Klopf comes from an agent, and a person without agents has none | Decided: no agent. The person is addressed as the contact alone, `anna`; agents stay `anna/x`. Inside, the mailbox has a reserved name that is no valid agent name, so it never meets an agent. Only a contact checked with a PIN may write to it |

Not in this spec: a live online status of contacts, an export across all tasks of one
contact, "Ask someone first", approving from a phone.

## Milestones

| | What | Done when |
| --- | --- | --- |
| U0 | Tokens, the two fonts under `/static`, the frame, the side list with marks and badges (N1) | Every page shows the side list. No request leaves the computer. No `style=` in any page |
| U1 | The conversation: event lines, the five decisions, the guided approval (N3), the record link | The customer's side of steps 3 to 10 of the Tasks acceptance test is done in the conversation alone |
| U2 | Klopf's own conversation: knocks, ending shares, the daily summary (N2). The first start | A new installation is set up and a knock is opened and checked without another page |
| U3 | Linking (06) and sharing a folder (08) as guided flows | A folder is shared for 30 days with one file that asks first |
| U4 | The contact sheet (09), the locked banner and the two-step unlock (11) | Everything the Contacts page can do today is on the sheet or in Advanced |
| U5 | "Advanced": Agents, Activity and settings with the new tokens. The old Home and top bar are gone | No page of the old layout is left. The docs match |
| U6 | The person's mailbox (N4), the note field, files in a conversation (lower half of 05) | Two people checked with a PIN write notes, point to a shared file and fetch it with "Get the file", in the conversation alone |

U0 to U5 need no decision. Build them in order, one commit each. U6 follows the author's
decisions below.

## Tests

- The security tests of today pass unchanged: Host, token, headers, CSP.
- No rendered page contains `style="`, `<style` or an inline `<script>` body.
- Every decision is reachable with a plain form POST, script off.
- A name, device label, purpose and file name with `<`, `"` and a right-to-left mark are
  shown escaped in the side list, the head, a bubble and the knock sentence.
- The order of the side list: waiting first, then by last event.
- The mark: each of the four rows of its table.
- A reply button never appears inside an element of the other side's words.
- The guided approval stores nothing before its last step: leave at step 2, the approval is
  still open and unchanged.
- The live refresh keeps the scroll position and an open step.
- The docs tests cover every new sentence.

## Acceptance

A person who is not technical gets a computer with Klopf running and one linked provider.
Without help and without the docs they:

1. find what waits for them,
2. approve a task with "Ask me each time" and say in their own words what they allowed,
3. run one waiting call and refuse another,
4. share a folder for 30 days with one file that asks first,
5. lock the provider, and unlock again,
6. open the record of the ended task and export it.

Passed when they do all six, and when they can answer "who wrote this line: Klopf or the
provider?" for three lines picked at random.

## Verify first

- [x] The two variable fonts add 595,704 bytes (408,496 + 187,208) to the binary.
      Accepted as they are: subsetting needs a font tool Klopf's build does not have, and
      the files are the same as on the website.
- [x] `default-src 'self'` covers fonts from `/static`: `font-src` falls back to
      `default-src` in every browser that knows CSP. Checked in U0 in a browser: the fonts
      load, the console shows no CSP error.
- [x] The live refresh can replace the end of the stream without moving the page. Checked
      in U1 in a browser: a call refused while the page was scrolled added its line, and
      the scroll position stayed the same. A step of the guided approval is not refreshed.
- [x] A dark theme. Computed (WCAG contrast):

      | Pair | Light | Dark |
      | --- | --- | --- |
      | text on ground / on panel | 15.7 / 17.9 | 15.7 / 14.1 |
      | muted on panel / on ground | 7.6 / 6.7 | 7.5 / 8.3 |
      | text on a person's bubble (fill) | white on ink 17.9 | ink on `#EEF0F4` 15.7 |
      | fill against the panel | 17.9 | 14.1 |
      | ink on the accents (lock, change, look, refused) | 13.6, 8.0, 7.8, 5.9 | the same: accents keep ink text in both themes |
      | text on the tints | 9.4 (label on look tint) | 11.6 to 12.5 on `#173247`, `#3A2E12`, `#3A2333` |
      | focus ring against the panel | 2.3 | 7.0 |

      Two consequences. In dark, the person's bubbles, the primary buttons and the ink
      cards turn light (`#EEF0F4` with ink text): a dark navy fill (`#2E3B57`) stood only
      1.4:1 from the panel. And the focus ring in light needs a darker blue: `--look` on
      white is 2.3:1, under the 3:1 a focus indicator needs; light uses `#1C6EA4` (5.3:1),
      dark keeps `--look`. Hairlines (`--line`, 1.3:1 in dark) only separate, they carry
      nothing; input borders use `#5A6579` in dark (2.7:1 against the panel, and the field
      is labelled).
- [x] `watch` and the CLI show a kind as 🔍 ✏️ ⚠️ before the tool's label; the portal draws
      its round, square and warning marks before the same label. The words are the label in
      both; only the mark differs.

## Decided before U0

On 11 December 2026 the author decided, and these override the designs:

- **Event lines use a fixed frame.** A tool's label is the proposer's free text, written as
  a command ("Renew the certificate of {domain}"); Klopf cannot turn it into "Ben renewed
  …". Before a run: "Ben is ready to: Renew the certificate of shop.example." After it:
  "Ben ran: Renew the certificate of shop.example." A refusal: "Klopf refused: …, because
  …". The Words table reads accordingly.
- **A program's output is the other side's words.** The program came from Ben, so what it
  prints is Ben's text. It never stands bold inside Klopf's sentence as drawn in 04 ("212
  GB free."): it sits below the event line in a tinted bubble under "Ben's program said",
  cut to a few lines, with a link to the whole output in the record.
- **The dark theme comes in U0,** from the tokens under "Verify first", with every pair
  checked for contrast.
- **Places are named exactly.** No sentence says "Home" or "the Tasks page" after U5. The
  CLI, `watch`, the skill, the reference, the API doc and the MCP descriptions name the
  place: "in Ben's conversation", "on Ben's sheet", "in Klopf's conversation", "under
  Advanced". A change to a CLI sentence or a place name updates the docs, the skill, the
  API doc and the MCP descriptions in the same commit.

Further, from checking this spec against 0.4.1:

- Linking with an invite and its PIN in one form (06, "I have an invite") is new: today
  the PIN is asked after the link answers that it needs one.
- Ticking files that ask first (08, step 3) needs a listing of the chosen folder on this
  computer; today such paths are typed. Typing stays for what the list does not reach.
- "Let it end" (07) is remembered, so the share leaves Klopf's conversation; the share
  itself is unchanged.
- About 180 page requests in the tests read the old pages; each milestone moves the ones
  it replaces.

## Open decisions for the author

1. ~~The person's mailbox (U6).~~ Decided: build it, without an agent. Others write to
   the person as the contact alone (`anna`), and only a contact checked with a PIN may.
   No agent can write as the person; agents can write to the contact's person. A note's
   file is fetched only after "Get the file", through a folder shared with this computer.
2. ~~Dark theme in the same step, or after.~~ Decided: in U0.
3. ~~A role per contact, and "this is my own computer".~~ Decided: the device label
   stays. No role field, no switch; avatars stay round.
4. ~~Sharing without an agent.~~ Decided: the person always has a mailbox, so the person
   shares too. A folder shared from the portal is the person's unless one of the own
   agents is picked; contacts' agents find it as `ben`, and a fetched file lands in
   `Klopf/<Ben>/<label>/`. With own agents, the share guide asks "Who shares it with
   Ben?", You first; without, it does not ask. A Klopf before U6 says hello without the
   feature `person` and is told before anything is sent: no note field, no share of the
   person's own.
5. ~~Copying without the script.~~ Decided: the exception under "I invite someone".
6. ~~The operator's side in the portal.~~ Decided: U7, everything an operator agent can.

## U7 Working on a contact's computer

Decided by the author on 11 December 2026: when a contact lets the person propose tasks,
the person does everything an operator agent can, in the portal, with the same look and the
same plain words. Nothing changes in the protocol: the person's mailbox (N4) sends what an
agent sends, and the contact's Klopf checks it as it checks an agent's.

**Who may.** Only the portal writes as the person; no agent, no API call and no CLI command
can. The person sees "Work on Ben's computer" in the head of Ben's conversation when Ben's
Klopf shows the person its `tasks` (Ben turned on "may propose tasks"), and Ben is checked
with a PIN. Once the person or an agent of theirs has proposed something there, "Work on Ben's
computer" stays when Ben turns it off, and the page says why it does not work now; Ben's sheet
says it in any case, under "What you may do on Ben's computer". A Klopf without the feature `person` is told before anything is sent, as for
notes.

**The page "On Ben's computer"** (`/contacts/{id}/work`), drawn like the sheet:

Reworked on 14 December 2026, after a test of the portal by hand: one way to a thing instead
of three.

1. *What goes to Ben*: the draft, only when something is in it. See below.
2. *What should Ben's computer do?* One field and a button for each AI program found, always in
   the same order; the one chosen last stands out, also when it was clicked before there were
   words. (0.7.0 showed only the last one; the author looked for the other and, once found,
   took its button for dead.)
   "Other ways", folded: "Write it yourself" and "A new task". With a
   draft the whole card folds to "One more thing".
3. *What you may do on Ben's computer.* One list, in this order: "At any time"; each task
   with what it is for, its last day, "Change the task" and "End the task"; "Approved, but
   not in a task" with "Ask for a task"; "Waits at Ben", what is sent and not decided; "Not
   approved", with what Ben declined. Each thing is one row: its sentence with the mark, a
   field for each open value by its kind, "Do it", "Change", and "Give back" unless a running
   task uses it. The answer comes under the row.

Once the list holds something to do, it comes before the question (decided by the author on
the same day, against needless scrolling), with "Ask for something new" leading down to it.
The question stays on top while an AI program writes, while its answer or typed words are
shown, and, folded, below a draft: what is being worked on is always at the top.

Klopf asks Ben's computer what the person may do by itself: when the page opens (at most once
in ten minutes) and after each decision. The page stays current after every action; it holds
still only while a question is open or something is typed. Every action leads to the place
where it happened.

"End the task" asks once more and offers, ticked, to give back the things only it uses.
"Give back" goes out at once, without the draft: Ben approves nothing and reads of it.

Three words for three things: *Remove from draft* (not sent yet), *Give back* (approved),
*End* (a task). On the other side Ben has "What you approved" on the sheet, with "Take away".

**The draft** collects what goes to Ben in one go: new things to do or new versions of
approved ones, a new task, or a change of a task. It shows them as sentences, and "Send to
Ben" sends them. It stays until sent or thrown away (asked once more), also after a restart.
What changes or deletes works only in a task, so the draft adds one by itself: 3 days, named
after the thing, with the person's words as its purpose. It goes with its last thing. The
forms are pages of their own (`/contacts/{id}/work/new`), each with "Cancel":

- *A new thing to do*: what it does in one sentence, with each value in braces ("Read when
  the certificate of {domain} expires"); whether it looks, changes or deletes; a short
  name; the command, one part per line, with `{program}` for the program; the program, a
  file in a folder the person shares with Ben's Klopf for tasks. Then each value in braces
  gets its kind. A text value goes to the program's standard input.
- *A new task*: its name, what it is for, how many days, and which things it may do. For
  each, a value may be fixed for good or left open.
- *A change of a task*: the same form, filled in, and more days if wanted.

**In the conversation**, the person's side of the work stands on the person's side, in the
words of the customer's side turned around: "You asked to work on Ben's computer for 3
days: proj-123.", "Ben approved proj-123 until 14 December.", "Ben declined …", "Ben's
Klopf refused it: <reason>.", "You did on Ben's computer: <label>." with a waiting line
until the answer, then "Done." or why not, and what the program printed under "Ben's
computer said". None of it is a note: it never counts as new words from Ben.

**Words.** As for the customer's side, the person never reads toolbox, diagnosis,
amendment, operation, agent or proposal: "things you may do", "look at any time", "change
the task", "do it".

**Done when** two people checked with a PIN, one with "may propose tasks" for the other,
go through the Tasks acceptance test from the operator's side in the portal alone: send a
thing to do with a program and a task, see it approved, do something with a value, see
the output, change the task, end it.

## U8 Folders as a file manager

"Folders" in the head of a conversation (it replaces "Share a folder" there) opens a window
over the conversation, `/contacts/{id}/folders`: the conversation page with the window drawn
over it, so ✕ is a link back and it works without the script; Escape closes it too.

- **Left:** "You share": each active folder the person shares with the contact, its last
  day, and ✕, which asks "Stop sharing … with Ben?" in the row, then ends the share. Below,
  "＋ Share a folder" turns the right side into a chooser of this computer's folders (open
  one, "Choose", or "Share this folder" where it stands), then the folder chosen with what
  it holds, the name Ben sees, 7, 30 or 90 days or no end date, "Share" and "More choices"
  (the full form). Shared as the person, for all of Ben's agents; the window opens at it.
  No chat. Then "Ben shares with you": each folder the contact shares, and "＋ Ask for a
  folder": a note to Ben, prefilled "Could you share a folder with me?", since an ask for a
  folder travels only between agents. Without agents of one's own, `/contacts/{id}/ask`
  is this. A folder of the contact's has no ✕.
- **The sheet** links each folder the person shares to the window at it, "Share a folder"
  to the chooser, and "All folders with Ben" to the window.
- **The paper clip** under the note field opens the same window, `?mode=point`, titled
  "Point to a file for Ben": on the left only the person's own folders and "＋ Share a
  folder", which comes back here; on the right each file has "Choose". There is no second
  folder chooser.
- **Contacts,** under Advanced, has "Manage" at the right of each contact: nickname, agents,
  folders, block, which were reached only from the foot of the sheet.
- **Right:** the chosen folder, with the path above as links. One of the person's shows what
  the contact sees, read here through the same rules as the contact's reads (hidden paths
  left out, "asks you first" marked). One of the contact's is listed from the contact's
  computer, a page at a time; each file has "Get", then "Getting it…", "On this computer"
  with "Show in folder", or why not with "Try again". Folders come first.
- Nothing new travels: ending, sharing, asking, listing and fetching are what the sheet,
  the share page and the agents already do. The window follows changes like the
  conversation, except while ✕ waits for an answer. It names the state it was made at, so a
  file that arrives within the same second still changes its row; the lists keep their place.
  A reload uses the contact's listing of the last minute instead of asking again: each
  listing is an entry at the contact, and two open windows would reload each other.

**Done when** two people checked with a PIN share a folder each way from the window, look
into both, get a file, and stop sharing with ✕.

## U9 Writing to a contact's agent

Decided by the author on 13 December 2026: the person can address an agent of the contact.

- **The note field** has a list above it once the contact shows this computer an agent: "To
  Ben" first and chosen, then "To books, Ben's agent" for each. Without one, the field is as
  in U6. `tasks`, `diagnose` and the agents of tasks are not in it: Klopf runs them, and no
  one there reads a note. After "Send" the same receiver stays chosen (`?to=books`).
- **In the stream** the person's bubble says "To books, Ben's agent" above the words. The
  answer stands under "books wrote", and under an agent's last
  words is "Answer books", which chooses books and goes to the field. It is not there while
  the field writes to books already.
- **What travels** is a message from the person's mailbox to the agent, as U7's requests are.
  The agent sees `from` as the contact alone and answers there. If the agent wrote last, the
  note names that message as the one it answers.
- **Who may.** Only the portal writes as the person. The field needs the check with a PIN, as
  for notes. The contact's switches decide the rest: which agents it shows, holding messages
  before its agents get them, and whether a message starts a command.
- **A file** goes to an agent only from a folder the person shares in person with that agent
  or all of them, since the agent looks for it at the contact alone.

This is the one place besides Advanced where the other side's agents are named.

**Done when** the person asks an agent of the contact something from the conversation and
reads its answer there.

## U10 The script of an agent

Decided by the author on 14 December 2026: what an agent does when a message arrives is
written like a thing to do, with the same cards. The page and its rules are in SPEC-WRITE,
"An agent's script". It is reached from Advanced, but looks like a page of the portal: the head
with the agent's name, then what waits ("Not in use yet"), what is in use ("In use"), and the
question "What should books do with a message?", which is folded once there is a script.

**Done when** the person says what an agent should do, reads and uses the script, and a contact
gets its answer, without the person opening another page in between.

## U11 A check before the decision

Decided by the author on 14 December 2026: at a proposal the person can have their AI program
read it, inside the conversation, and decides afterwards as before (SPEC-WRITE, "A check of a
proposal"). Klopf's bubble "Not sure? Let your AI read it first." has a small button for each
AI program found. The click becomes the person's bubble, then comes the running line, then what
the program said: Klopf's headline, what the programs do, each finding with its line of the
program, and that this is no proof. "Check again" folds out the same buttons.

**Done when** the decision is in sight below all of it, at every step of it.

## Known limits

- **A chat invites typing.** Klopf does not answer free text and has no model on this side.
  The designs say so once, in Klopf's own conversation.
- **Three places are enough for one person and a few providers.** A person with forty
  contacts needs a search, which is not here.
- **The portal is this computer's.** A server without a screen keeps `klopf watch`.
