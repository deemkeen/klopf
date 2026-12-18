# Milestone checks

## M1 Skeleton

Check from the spec: two daemons exchange `hello`, and `klopf status` prints the device ID.

### 1. Automated

    cargo test

Pass: every test passes. The M1 tests are:

- `tests/hello.rs`
  - two daemons exchange `hello` in both directions
  - the device ID survives a restart
  - a peer without a common version gets `unsupported_version` and the connection is closed
  - a first frame that is not `hello` gets `bad_request` and the connection is closed
  - unknown types, non-JSON, oversized and truncated frames get errors
  - 1,000 random and mutated frames never make the daemon panic
- `tests/local_web.rs`
  - a foreign `Host` is rejected
  - the API rejects calls without the token or with a wrong one
  - no CORS headers are sent
  - files have mode 0600 and the directory 0700
- Unit tests for framing, messages, the key and token files, and the store.

### 2. `klopf status`, by hand

    cargo build --release --bins --examples
    ./target/release/klopf status

Pass: it prints "Klopf has not been started on this computer yet."

In a second terminal:

    ./target/release/klopf daemon

Pass: it prints "Klopf is running." and the address of the web UI. Then, in the first terminal:

    ./target/release/klopf status

Pass: it prints `Device ID` with 64 hex characters, and within a few seconds
"Endpoint online. Others can reach this computer." Stop the daemon with Ctrl-C and start it
again: the device ID stays the same. After Ctrl-C, `status` says the daemon is not running.

### 3. Two daemons exchange hello over the real network

With `klopf daemon` running, on the same machine or on another one in another network:

    ./target/release/examples/hello <device ID from klopf status>

Pass: it prints `hello from <short id>: software klopf/0.1.0, versions [1], ...`. The daemon's
log prints `hello peer=<short id>`.

`examples/hello` starts a second daemon in a temporary data directory, so it does not touch
your own. `klopf link` replaces it in M2.

### Notes

- The daemon uses the real data directory, `~/Library/Application Support/klopf` on macOS.
  To test without it, add `--data-dir /tmp/klopf-test` to both `daemon` and `status`.
- The page at `http://klopf.localhost:7557/` is a placeholder until M2.

## M2 Linking

Check from the spec: linking by invite works in under a minute. Linking by address works
after Open. A used invite is refused.

### 1. Automated

    cargo test

New in M2:

- `tests/linking.rs`
  - link by invite
  - a used invite, an expired one and a made-up one are each refused and become a knock
  - link by address after Open (mutual consent)
  - Decline stops the knocker
  - Block gets no answer, not even with an invite
  - an invite used while the inviter is offline links once the inviter is back
  - `invite_only` drops address knocks
  - at most 20 pending knocks: the 21st gets `busy`
  - own address and missing setup are refused
  - links survive a restart
- `tests/web_ui.rs`
  - first run, then an invite after Start, Create invite and Copy
  - forms without the page token are refused
  - a GET on `/i` and `/c` changes nothing
  - the paste box answers with the four sentences (five since M6, with "The other person declined.")
  - every Contacts action, with Block and Remove asking once
  - a name and device label full of HTML arrive escaped on every page
- Unit tests for the four link strings, secrets, invites, contact lookup by name or ID prefix,
  and the schema migration from M1.

### 2. By invite, two people, two computers

Your daemon from M1 still runs the M1 build. Stop it with Ctrl-C and start the new one.
Its data directory is migrated on start.

Both run `./target/release/klopf daemon` and open `http://klopf.localhost:7557/`.

1. Ben: enter a name, **Start**, **Create invite**, **Copy** next to the link.
   Send the link through any messenger.
2. Anna: open the link. If her Klopf is new, the first-run form comes first, then
   "Link with device xxxxxxxx?". **Confirm**.
3. Pass: Anna sees "You are linked with Ben." and "Choose what Ben can see". Within 3 seconds
   Ben's Contacts page lists Anna, linked by invite, without a reload.
   Time from Ben's Create invite to Anna's answer: under a minute.
4. Someone else opens the same link and confirms. Pass: "This invite was already used or has
   expired. You knocked instead." Ben sees them under Knocking.

Without a browser link: `klopf invite` on one side, `klopf link 'klopf:...'` on the other.

### 3. By address

1. Anna copies the text line under "Your address" and sends it. Ben pastes it into
   "Got a link?" and clicks **Link**. Pass: "You knocked. Waiting for an answer."
2. Anna's Contacts tab shows a badge and the tab title "(1) Klopf" within 3 seconds.
   Under Knocking: Ben's name, his computer name, the short ID, and Open, Decline, Block.
3. Anna clicks **Open**. Pass: "You are linked with Ben." on her side. Ben's Contacts page
   moves Anna from Waiting to Contacts within 3 seconds.

Also try **Decline** (Ben's waiting knock disappears within seconds) and **Block** (it asks
once; Ben keeps waiting and cannot tell).

### Two daemons on one computer

Give the second one its own data directory and port:

    ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 daemon

An invite link from the first daemon points at port 7557, which is the inviter's own daemon
on a shared machine. Open it on the second one by changing the port in the link to 7558, or
paste the text line into the second one's Home page. (Since M6, the page on 7557 offers
"Open with …" for the other daemon instead; see "Links between daemons on one computer".)

## M3 Agents

Check from the spec: a hidden agent is absent from the list the contact sees.

### 1. Automated

    cargo test

New in M3, `tests/agents.rs`:

- a hidden agent is absent from `agents.list`, from `GET /api/contacts/{id}/agents` and from
  the contact page; shown, it appears; hidden again, it is gone
- visible to all contacts, and to one contact only, with three daemons
- a device that is not an accepted contact gets `unknown_contact`, even for an agent visible
  to all; a knocker who was not let in is no different
- an `agents` frame sent as a request is a `bad_request`
- removing a contact forgets what it could see; a deleted agent's name starts hidden again
- an unreachable contact gives "Ben's computer is not reachable right now."
- the API: add, bad names, duplicate names, visibility by name or `*`, only linked contacts
- the Agents page: add, the switches, All contacts on and off, Delete asks once
- the contact page: "What Anna sees" switches, "What Anna shows you" after Refresh
- an agent description full of HTML arrives escaped
- linking again after the other side removed us

Unit tests cover agent names, the visibility filter, and cleaning what another device sends.

### 2. Two people, by hand

Stop the M2 daemon with Ctrl-C and start the new build on both computers. Ben and Anna are
already linked from M2.

1. Ben: `klopf agent add books --description "Bookkeeping questions"` and
   `klopf agent add secret`. Pass: both print "... It is hidden until you choose who sees it."
2. Anna: open Contacts, click Ben. Pass: under "What Ben shows you" it says
   "Ben shows you no agents yet."
3. Ben: open Agents. Both agents say "Visible to nobody". Turn on the switch **Anna** under
   `books`. Pass: "Saved" next to it, and the line reads "Visible to Anna".
4. Anna: **Refresh**. Pass: `books` with "Bookkeeping questions". `secret` is not there.
5. Ben: turn the switch off again. Anna: **Refresh**. Pass: `books` is gone.

The same from the command line on Ben's side: `klopf agent show books --to Anna`,
`klopf agent hide books --from Anna`, `--to-all`, `--from-all`. And on Anna's side:

    curl -s -H "Authorization: Bearer $(cat ~/Library/Application\ Support/klopf/api-token)" \
      http://127.0.0.1:7557/api/contacts/Ben/agents

Also worth a look:

- **All contacts** on: every contact switch is checked and greyed out. Off again: visible to
  nobody, not back to the old choices.
- The name field turns red while you type a name like `Bad_Name`.
- **Connect an agent** under each agent: the MCP configuration and two commands, each with
  Copy. `klopf send` and `klopf inbox` arrive in M4 and M5, so they do not work yet.
- Ben's daemon stopped: Anna's Refresh says "Ben's computer is not reachable right now."
  after up to 10 seconds.

### One change to M2

Linking with someone who is already a contact used to answer "You are linked with Ben."
without asking Ben. If Ben had removed Anna, that was a dead end. Now Klopf knocks once more:
still linked, nothing changes; Ben removed her, Anna knocks again (with the invite, if she
used one).

## M4 Messages

Check from the spec: a message sent while the peer is offline arrives after it comes back,
once.

### 1. Automated

    cargo test

New in M4, `tests/messages.rs`:

- a message sent while the peer is stopped arrives after it starts again, exactly once
- a message and a reply, through `POST /api/messages` and `GET /api/inbox`
- a hidden agent and a missing agent get the same `not_found`; the sender shows
  "Ben has no agent with that name that you can see."
- the responder's checks in order: `unknown_action`, `deadline_passed`, `bad_request`,
  `too_large` (16,384 bytes pass, 16,385 do not), `unknown_contact`
- the same request `id` sent twice is stored once
- fault injection: the answer is lost after Ben stored the message; the retry with the same
  `id` gets `done`, and the inbox holds one entry
- a message past its deadline ends as `expired`
- the 61st request in a minute gets `busy` with `retryAfter`
- `POST /api/messages` refuses an unknown agent, a bad receiver, an empty or too long text,
  and a contact that is not linked
- an inbox call with `wait` returns when a message arrives; fetched messages stop counting
  as unread; the cursor survives a restart
- the Activity page: sentences, labels, the rejected reason, filters, and the full text
  escaped with its line breaks

Unit tests cover the store (once per contact and `id`, cursor, unread count, outbox states,
expiry, filters), backoff, the rate limit, request IDs, and the spec's `request` and `result`.

### 2. By hand, on one computer

`klopf send` and `klopf inbox` come in M5, so this check sends with curl. Start Ben and Anna
as in M3, link them, and give them agents:

    ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 daemon
    ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 daemon

    export KLOPF_DATA_DIR=/tmp/klopf-ben KLOPF_PORT=7557
    ./target/release/klopf agent add books
    ./target/release/klopf agent show books --to Anna
    KLOPF_DATA_DIR=/tmp/klopf-anna KLOPF_PORT=7558 ./target/release/klopf agent add tax

1. Stop Ben's daemon with Ctrl-C.
2. Anna sends:

       curl -s -H "Authorization: Bearer $(cat /tmp/klopf-anna/api-token)" \
         -H 'Content-Type: application/json' \
         -d '{"from":"tax","to":"ben/books","text":"Sent while you were offline."}' \
         http://127.0.0.1:7558/api/messages

   Pass: `"state":"queued"` and `"reason":"Waiting. Ben's computer is offline."`. Anna's
   Activity page (`http://klopf.localhost:7558/activity`) shows "tax sent a message to
   ben/books" with the same sentence.
3. Wait a minute. Start Ben's daemon again with the same command.
4. Pass: within a few seconds Anna's Activity page says **Delivered**, without a reload.
   Ben's Activity tab shows a badge and "(1) Klopf", and the row "books received a message
   from anna/tax" with "Waiting for books to read it". A click shows the full text.
5. Ben's agent reads it:

       curl -s -H "Authorization: Bearer $(cat /tmp/klopf-ben/api-token)" \
         'http://127.0.0.1:7557/api/inbox?agent=books&after=0'

   Pass: exactly one message, `"from":"anna/tax"`. Ben's page now says "Read by books" and
   the badge is gone.

Also worth a try:

- A reply: `-d '{"from":"books","to":"anna/tax","text":"Yes.","replyTo":"<id>"}'` to
  `http://127.0.0.1:7557/api/messages` with Ben's token. Anna's inbox shows `replyTo`.
- An inbox call that waits: add `&wait=30` and send from the other side meanwhile. It
  answers as soon as the message arrives.
- A message to a hidden agent: Activity shows "Not delivered" with "Ben has no agent with
  that name that you can see."

### Choices where the spec is silent

- `POST /api/messages` waits up to 2 seconds for the first try, so it usually answers
  `done` right away. After that it answers `queued`.
- Retries go 1, 2, 4 seconds and so on up to 5 minutes. A contact that connects to us, and
  our own endpoint coming back online, make its queued messages due at once.
- `GET /api/inbox` without `after` continues from what the agent fetched last, at most 100
  messages per call. With `after` it reads from there. Either way the highest `seq` returned
  counts as fetched.
- A queued message to a contact that was removed or blocked since ends as rejected.
- The responder checks in the spec's order, so the stored outcome (step 7) comes after
  the deadline and visibility checks. A retry of a message that was already stored, sent
  after its agent was hidden, gets `not_found`.

## M5 Agent access

Check from the spec: Claude Code and a second agent exchange a message and a reply.

### 1. Automated

    cargo test

New in M5, `tests/agent_access.rs`, running the real `klopf` binary:

- `klopf send` and `klopf inbox`: a message, one JSON line per message, nothing twice, a
  reply with `--reply-to`, a refusal with the reason and a failing exit code
- `klopf send` while the peer is offline: "Waiting. Ben's computer is offline. Klopf keeps
  trying for 24 hours."
- `klopf inbox --wait` returns as soon as a message arrives
- two MCP servers over stdio, spoken to with JSON-RPC as Claude Code does: the four tools,
  the warning in the description of `klopf_inbox`, the agent registered hidden on first
  start, contacts with their agents, a message and a reply, no replay after a restart, and
  refusals as tool errors with the reason
- `klopf mcp` without a running daemon answers each tool with how to start it
- `klopf mcp` refuses an agent name that does not fit the pattern

### 2. Claude Code and a second agent, on one computer

Anna's agent is Claude Code over MCP. Ben's agent is the CLI: you play it in a terminal.

1. Start the two daemons from M4 (`/tmp/klopf-ben` on 7557, `/tmp/klopf-anna` on 7558),
   linked, with `books` visible to Anna.
2. Connect Claude Code as Anna's agent `tax`. In the folder where you run Claude Code:

       claude mcp add klopf -- "$PWD/target/release/klopf" --data-dir /tmp/klopf-anna --port 7558 mcp --agent tax

   Use the full path to the binary. The Agents page on `http://klopf.localhost:7558/agents`
   shows the same as JSON under "Connect an agent", once `tax` exists.
3. Start Claude Code and run `/mcp`. Pass: `klopf` is connected with four tools. Anna's
   Agents page now lists `tax`, "Visible to nobody".

   **Show `tax` to Ben now**, or Ben cannot answer: turn on the switch for Ben on
   `http://klopf.localhost:7558/agents`, or run

       KLOPF_DATA_DIR=/tmp/klopf-anna KLOPF_PORT=7558 ./target/release/klopf agent show tax --to ben
4. Ask Claude Code: "Use klopf to list my contacts, then ask ben/books whether he has the
   November receipts." Pass: it calls `klopf_contacts`, sees `ben/books`, and
   `klopf_request` answers `done`.
5. Ben's agent reads and replies, in a terminal:

       export KLOPF_DATA_DIR=/tmp/klopf-ben KLOPF_PORT=7557
       ./target/release/klopf inbox --agent books

   Pass: one JSON line from `anna/tax`. Copy its `id` and answer, all on one line:

       ./target/release/klopf send --from books --reply-to 01M96C6NX20NA819NH6Y2VQES1 anna/tax "Yes, 14 receipts."

   with your own `id` in place of the example. Pass: "Delivered to anna/tax." If it says
   "anna has no agent with that name that you can see.", `tax` is still hidden from Ben
   (step 3). A refused message is not tried again: show it, then send again.
6. Ask Claude Code: "Check your klopf inbox." Pass: it calls `klopf_inbox` and reports Ben's
   reply, with `replyTo` set to its own message.

Both Activity pages show the two messages. Anna's tab showed the badge until Claude Code
read the reply.

To remove the server from Claude Code afterwards: `claude mcp remove klopf`.

A second MCP agent instead of the CLI works the same way: any MCP client with
`["--data-dir", "/tmp/klopf-ben", "--port", "7557", "mcp", "--agent", "books"]`.

### Choices where the spec is silent

- `klopf send` joins several words into one text, so quotes are optional. `--reply-to`
  answers a message. A refused message exits with code 1.
- `klopf_contacts` lists each linked contact with `contact` (what goes before the slash),
  the agents as `to` values with descriptions, and a `note` when the contact is offline.
- Tool failures, like an unknown contact, come back as MCP tool errors carrying the same
  sentence as the web UI, so the agent can tell its user.
- `klopf mcp` starts even when the daemon is not running, and each tool then says how to
  start it. Logs go to stderr; stdout carries only the protocol.

## M6 Acceptance

Check from the spec: the acceptance test passes with two outside testers. The reply from
step 7 shows in one conversation with Anna's message, on both sides.

New in M6: conversations (SPEC, "Activity"): the activity list shows one row per
conversation, and the detail page shows the whole conversation. Also fixes from a review
of the code against the SPEC:

- **Home updates by itself** (SPEC, "Home" and "Live updates"). It used to stay as it
  was until you clicked elsewhere, so at step 4 Ben did not see that Anna had used his
  invite. Now the invite lines go away and "You are linked with Anna." appears with the
  button "Choose what Anna can see". A reload keeps a new invite and the answer to "Link".
- **No full device ID in Activity.** A message with a device that is no longer a contact
  showed its 64-character ID in the sentence. Now it shows the first 8 characters.
- **"Only accept invites" drops every knock without a secret.** Before, someone already
  knocking still got an answer. Their knock stays in the list, and you can still open the
  door yourself.
- **The empty Agents list says what to do:** "No agents yet. Add one below."

### 1. Automated

    cargo test

New in M6:

- `store::messages`: a conversation over five messages in both directions, the same from
  each of them. A `replyTo` from another contact, from another agent, in the same direction
  or naming nothing links nothing. A window of at most N lines around the open message.
- `store::messages`: one activity row per conversation with its count, and conversations
  found for messages stored before this version.
- `tests/messages.rs`: one row for a message and its reply on the activity list, opening
  the newest message. The two as one conversation on both sides, the start
  of each text escaped and marked when cut, "Reply to" as a link, and a `replyTo` from
  another of Ben's agents linking nothing.
- `tests/web_ui.rs`: Home reloads by itself, marks a new invite, and says who used it.
- `tests/linking.rs`: with "Only accept invites", a knock that was already waiting gets no
  answer.
- `daemon::messages`: a device that is no longer a contact shows as 8 characters.
- `tests/web_ui.rs`: daemons on one computer see each other, never themselves, under their
  new name after setup; the landing page offers the other one and knows its own invite;
  a stopped daemon and a stale file leave the list. Links name port 7557.

### 2. The conversation, on one computer

Rebuild and restart the two daemons from M5. The data stays: on start, the store finds
the conversations among the messages it already has.

    cargo build --release

1. On Anna's Activity page (`http://klopf.localhost:7558/activity`). Pass: one row
   "tax and ben/books · 2 messages", with "tax received a message from ben/books" and
   "Yes, 14 receipts." below it. A message without a reply has a row of its own.
2. Click that row. Pass: Ben's reply opens. Under the text, a "Conversation" card with two
   lines, oldest first: your question, as a link, and the reply, marked "This message".
   "Reply to" is a link to your question.
3. Do the same on Ben's side (`http://klopf.localhost:7557/activity`). Pass: one row
   "books and anna/tax · 2 messages", and the same two messages from Ben's side: "books
   received a message from anna/tax" and "books sent a message to anna/tax".
4. Open a message that nobody answered. Pass: no "Conversation" card.

### 3. Home updates by itself, on one computer

1. Stop the two daemons and start them with fresh data directories, for example
   `/tmp/klopf-ben2` on 7557 and `/tmp/klopf-anna2` on 7558. Set up both.
2. On Ben's Home, click "Create invite". Copy the text line. Do not click anything else.
3. In a terminal, as Anna:

       ./target/release/klopf --data-dir /tmp/klopf-anna2 --port 7558 link 'klopf:…'

   Pass: within 3 seconds, without a click, Ben's invite card shows "You are linked with
   Anna." and "Choose what Anna can see", and the invite lines are gone.

### 4. Links between daemons on one computer

Links always name port 7557. Daemons on one computer know of each other, so a link that
lands on the wrong one offers the right one.

1. Rebuild (`cargo build --release`) and restart both daemons: Ben on 7557, Anna on 7558.
   Pass: `ls ~/Library/Caches/klopf/running` shows `7557.json` and `7558.json`.
2. On Ben's Home, click "Create invite" and open the link in the browser. Pass: it opens
   on 7557, says "This is your own invite.", has no Confirm, and offers
   "Open with Anna · …".
3. Click that button. Pass: Anna's page on 7558 asks "Link with device …?" with Confirm.
   Confirm links the two.
4. Create an invite on Anna's Home (7558) and open its link. Pass: it opens on Ben's 7557,
   which asks "Link with device …?", and below "Not you? Open it with another Klopf on this
   computer:" with Anna's button.
5. Stop Anna's daemon with Ctrl-C. Pass: `7558.json` is gone, and Ben's landing pages offer
   no other daemon.

### 5. Shorter links and the colors switch

Links write the device ID and the secret in base58 now. Links handed out before still work.

1. Rebuild and restart both daemons. Create an invite on Ben's Home. Pass: the link is
   about 88 characters, `http://klopf.localhost:7557/i#` followed by about 44 letters and
   digits, a dot and about 14 more. The text line starts with `klopf:` and is about 64.
2. Open it with Anna and confirm. Pass: "Link with device …?" shows the same 8 characters
   as Ben's contact page, and the two are linked.
3. An invite created before this change, if one is still open, or an address in the earlier
   form (`klopf:` and 64 hex characters, from `klopf status`) pasted into "Link". Pass: it
   is accepted as before.
4. Click the round button at the right of the top bar. Pass: each click goes Auto, Light,
   Dark, Auto; the icon changes, and hovering shows what is on and what a click does.
5. Choose Dark, then reload and open another page. Pass: it stays dark, with no light
   flash. Choose Auto: the colors follow the Mac's setting again (System Settings,
   Appearance).

### 6. The acceptance test, two outside testers

Result: passed on 6 December 2026, as the owner reported. The notes per criterion are not recorded in this file.

Two people who have never used Klopf, on two computers in two different networks (for
example home Wi-Fi and a phone hotspot). Give each a build of `klopf` and nothing else
except one sentence: "Run `klopf daemon` and open the address it prints." You watch and
take notes; do not help unless they are stuck for two minutes, and write down where.

The script is in SPEC.md, "Goal and acceptance test". What to note for each pass criterion:

| Criterion | How to check |
| --- | --- |
| Steps 3 and 4 in under one minute, without instructions | Time from Ben clicking "Create invite" to both UIs showing the other person |
| No account, not reachable from the internet | Nobody signs up anywhere. `lsof -nP -iTCP:7557 -sTCP:LISTEN` shows only `127.0.0.1` and `[::1]` |
| Cutting the network in step 6 delivers exactly once | Turn off Ben's Wi-Fi before Anna's agent sends. Anna's Activity shows "Waiting. Ben's computer is offline." Turn it on again. Ben's inbox has the message once, and Anna's label turns to "Delivered" |
| A hidden agent never appears to Anna | Ben adds a second agent and leaves it hidden. It is not in Anna's contact page, not in `klopf_contacts`, and a message to it ends "Not delivered" with "Ben has no agent with that name that you can see." |
| The conversation | After step 8, both Activity pages show Anna's message and Ben's reply as one row, "· 2 messages", and in one conversation on the detail page |

Step 6 uses Claude Code over MCP, as in M5. Step 7 uses a different product over MCP if
possible: that settles "Verify first" in the SPEC for the second agent.

Also for "Verify first", note for each tester:

- the browser and operating system, and whether the link opened the landing page
- the messenger the invite went through, and whether the link was clickable there

Write down every place a tester hesitated, every sentence they read aloud twice, and every
error. Those are the fixes for M6.

### Settled in the SPEC

The review also found five places where the code was right and the SPEC unclear or in
conflict with itself. The SPEC now says:

- The contact page shows the short device ID with Copy for the full one.
- "No page displays a full device ID" is about the page. Page addresses may carry it.
- "A GET never changes state" is about pages. The API needs the token, which another site
  cannot send, so `GET /inbox` may advance the read cursor.
- A frame that cannot be read gets `bad_request` from any device, because its type is
  unknown.
- "Link" answers with five sentences, including "The other person declined."

## M7 Groundwork

Check from SPEC-STAGE2: all Stage 1 tests pass. Two daemons see each other's features.

New in M7:

- **The four review fixes of Stage 1** were already in `4fceb6c`, which `stage-2` starts
  from: the security headers, the known `id` checked before the deadline, `no-store` on
  pages, and knocks that end after 14 days.
- **Schema version 7:** the tables `grants`, `approvals`, `fetches`, `receipts`, `asks`,
  `events` and `pins`, and the new columns of `contacts` (`hold_outgoing`, `verified_at`,
  `inbox_name`, `types`) and `messages` (`ref_label`, `ref_path`). A Stage 1 data directory
  is updated when the daemon starts.
- **`hello` lists `"features": ["grants", "pin"]`.** Each daemon notes what the other listed.
- **The `status` frame** and the `retry` value `after_new_grant`, ready for M9 and M11.
- **The order of the checks on a request** follows SPEC-STAGE2: `do` comes before the known
  `id`. No answer changes, because a known `id` always had a known `do`.
- **The code is formatted with `cargo fmt`**, in a commit of its own before M7.
  `rustfmt.toml` keeps lines up to 120 characters.

### 1. Automated

    cargo fmt --check && cargo clippy --all-targets && cargo test

Pass: no formatting diff, no clippy warning, and 153 tests pass, the 144 of Stage 1 included. New:

- `tests/hello.rs`
  - two daemons see each other's features, on the side that opened the connection and on
    the side that answered
  - a peer that sends `hello` like Stage 1, with no features, has none; unknown features are
    dropped, and the last `hello` counts
  - a `status` frame sent as a request gets `bad_request`
  - the fuzz test also mutates `status` and a `hello` with features
- `proto::msg`: the features in `hello`, the `status` frame of the spec, `after_new_grant`
- `store`: a Stage 1 store (version 6) with a contact and a message moves to version 7 and
  keeps them; a contact accepts `["documents", "images"]` by default; the keys of `grants`
  and `approvals` and the unique label per own agent and contact

### 2. By hand: two daemons see each other's features

This uses Ben and Anna from M4 to M6 on one computer, `/tmp/klopf-ben` on 7557 and
`/tmp/klopf-anna` on 7558. Their data is updated to Stage 2 on start. To keep a copy:

    cp -R /tmp/klopf-ben /tmp/klopf-ben-stage1
    cp -R /tmp/klopf-anna /tmp/klopf-anna-stage1

1. Stop both daemons with Ctrl-C. Build:

       cargo build --release --bins --examples

2. Start them again, each in its own terminal:

       ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 daemon
       ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 daemon

   Pass: both print "Klopf is running." Then, in a third terminal:

       sqlite3 /tmp/klopf-ben/klopf.sqlite 'PRAGMA user_version'

   Pass: `7`. Ben's Activity page (`http://klopf.localhost:7557/activity`) shows the old
   messages as before.

3. On Anna's side open `http://klopf.localhost:7558/contacts`, click Ben, and click
   **Refresh** under "What Ben shows you".

   Pass: Ben's terminal shows a line that ends with `hello peer=… features=grants,pin`, and
   Anna's terminal one with `peer features peer=… features=grants,pin`. The 10 characters
   after `peer=` are the start of the other daemon's device ID (`klopf status`).
   "peer features" shows once per peer after a start. To see it again, restart the daemon.

4. Optional, the same from a throwaway daemon:

       ./target/release/examples/hello $(KLOPF_DATA_DIR=/tmp/klopf-ben KLOPF_PORT=7557 ./target/release/klopf status | awk '/Device ID/{print $3}')

   Pass: it prints `features ["grants", "pin"]`, and Ben's terminal shows
   `features=grants,pin` for the throwaway daemon.

If `/tmp/klopf-ben` and `/tmp/klopf-anna` do not exist, start the two daemons with these
directories, open each Home page, enter a name, click **Start**, and link them with
`klopf invite` on Ben's side and `klopf link 'klopf:…'` on Anna's (with
`--data-dir /tmp/klopf-anna --port 7558`).

### Choices where the spec is silent

- A daemon keeps the features of each device in memory, from that device's last `hello` in
  either direction, and keeps only the features it knows. Nothing is stored: every exchange
  starts with `hello`, so the features are known before a Stage 2 message could go out.
- `after_new_grant` ends an outgoing message as rejected, like `never`.
- Schema version 7 holds the whole data model of SPEC-STAGE2. A later milestone that needs a
  column the spec does not name adds a step of its own. Version 7 also adds indexes for the
  queues, and a unique index on the label of the active grants that one own agent gives to
  one contact.

## M8 Grants

Check from SPEC-STAGE2: Ben shares a folder and Anna's page shows it within 5 seconds. After
"End now" it is gone.

New in M8:

- **Grants:** create, change and end a shared folder. Each change raises the version and is
  signed again (`klopf-grant-1`). The folder and the exceptions never leave the computer.
- **Telling the other side:** `grant.offer` and `grant.revoke` right after each change (one
  try, 10 seconds), and `grants.list` after `hello` on a new connection, when the contact page
  opens, and on Refresh, at most once a minute per contact. The grantee runs checks 1 to 4
  before it stores a grant, and marks a grant missing from the full list as revoked.
- **The end:** 7, 30 or 90 days, a date, or no end. The end is the last second of that day in
  local time. Ben's daemon checks every minute and ends what has passed.
- **Folders that cannot be shared:** a whole disk, the home folder, Klopf's own folders, hidden
  folders, and links or things that are not folders. Each has its fixed sentence.
- **API:** `GET /grants`, `POST /grants`, `PATCH /grants/{id}`, `DELETE /grants/{id}`,
  `GET /folders`. Errors carry `code` where SPEC-STAGE2 names one (`forbidden_folder`,
  `label_taken`, `bad_path`).
- **CLI:** `klopf share`, `klopf shares [--received]`, `klopf extend`, `klopf unshare`.
- **Web UI:** the page "Share a folder" with its folder picker, which works without the
  script. On the contact page, "Folders you share with Anna" and "Folders Anna shares with
  you". On the Agents page, "Shares N folders".

### 1. Automated

    cargo fmt --check && cargo clippy --all-targets && cargo test

Pass: no formatting diff, no clippy warning, and 219 tests pass, the 153 up to M7 included.
New:

- `tests/grants.rs`
  - a shared folder reaches Anna within 5 seconds, and End now removes it there within 5
    seconds; Anna's page never shows Ben's local path
  - a change raises the version and reaches Anna
  - an expired share ends on both sides, and "Share again" makes the same grant active again
  - a share made while Anna is offline arrives by pull when she connects; a share missing from
    the full list is marked revoked; a second pull within a minute does not go out
  - every folder that cannot be shared gets its sentence and `forbidden_folder`; a taken label
    gets `label_taken`, a bad exception `bad_path`
  - deleting an agent ends what it shares
  - the folder list for the picker leaves hidden entries out
  - the new API paths refuse a call without the token
  - a Stage 1 peer, whose `hello` lists no features, gets no Stage 2 message, and its contact
    page says "… needs to update Klopf."
  - sharing from the contact page takes four actions: Share a folder, Choose, Use this folder,
    Share. End now asks once
- `tests/web_ui.rs`: the share page and the folder sections escape the contact's name, and
  the share page has no inline script or style
- `tests/hello.rs`: the fuzz test also mutates the four grant messages
- Unit tests: the path rules (one case per rule; exceptions at, below and beside), signing
  and checking a grant, a receipt and an acknowledgement (each also with one changed byte),
  the grantee's checks, one field at a time, end dates in local time (Berlin, Tokyo, New
  York), the folders that cannot be shared, the summary count, and the label from a folder
  name

### 2. By hand: Ben shares a folder, Anna sees it, Ben ends it

This uses Ben on 7557 and Anna on 7558, as in M7. Allow 10 minutes.

1. Stop both daemons with Ctrl-C. Build and start them again, each in its own terminal:

       cargo build --release --bins
       ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 daemon
       ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 daemon

2. Make a folder to share, in a third terminal:

       mkdir -p ~/Desktop/klopf-test/receipts/2026 ~/Desktop/klopf-test/receipts/private
       echo hi > ~/Desktop/klopf-test/receipts/a.txt
       echo hi > ~/Desktop/klopf-test/receipts/2026/b.txt
       echo hi > ~/Desktop/klopf-test/receipts/private/c.txt

3. Ben needs an agent and Anna one that Ben sees. If they do not exist yet:

       ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 agent add books
       ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 agent add tax
       ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 agent show tax --to Ben

4. Put two browser windows side by side. On the left Ben's
   `http://klopf.localhost:7557/contacts`, click **Anna**. On the right Anna's
   `http://klopf.localhost:7558/contacts`, click **Ben**, and scroll down to
   "Folders Ben shares with you".

   Pass: Anna's page says "Ben shares no folders with you."

5. On Ben's page click **Share a folder**. Paste the full path of `~/Desktop/klopf-test`
   (for example `/Users/you/Desktop/klopf-test`) into Folder and click **Choose**. In the
   picker click **receipts/**, then **Use this folder**.

   Pass: Name reads `receipts`, For reads `tax`, and the box at the bottom says "tax can list
   and read 3 files in 3 folders. It cannot change anything." If books was hidden from Anna,
   the page says "books is hidden from Anna. Sharing makes it visible to them."

6. Click **Add an exception**, then **private/**, then **Use this folder**. Leave "Ask me
   first". Click **Share** and look at Anna's window right away.

   Pass: Ben's page says "Shared. Anna's Klopf learns of it within seconds if their computer
   is online." and lists `receipts` "through books, for tax, until …, 1 exception". Within 5
   seconds, without a reload, Anna's page shows "receipts from books, for tax, until …" and
   "Some files need Ben's OK." Ben's folder path appears nowhere on Anna's page.

7. On Ben's page click **End now** next to `receipts`. A question appears. Click **End now**
   in it.

   Pass: Ben's page says "receipts is no longer shared." and the row reads "Ended on …" with
   **Share again**. Within 5 seconds Anna's page says "Ben shares no folders with you." again.

8. Optional, the CLI:

       ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 share ~/Desktop/klopf-test/receipts --as receipts --with Anna/tax --days 7
       ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 shares --received
       ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 unshare receipts --with Anna
       ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 share ~ --as home --with Anna

   Pass: the first prints "Shared. …". The second lists "receipts from Ben/books, for tax,
   until …". The third prints "receipts is no longer shared." The last refuses with "Your
   home folder holds too much. Pick a folder inside it."

9. Clean up: `rm -r ~/Desktop/klopf-test`.

Run on 7 December 2026 on 7560 and 7561 through the public relays: steps 5 to 8 passed. The
share reached Anna's daemon 5 ms after Ben's click, by the logs.

### Choices where the spec is silent

- **"her computer":** the spec's sentences "…if her computer is online" and "…makes it
  visible to her" are examples with Anna. The UI does not know a contact's pronoun, so it
  says "their" and "them", as Stage 1 already does in "Their computer gets no answer".
- **Sentences the spec does not give:** the question for End now ("End sharing receipts with
  Anna now? Their agents cannot read it anymore."), "receipts is no longer shared.", and the
  error sentences for a bad label, a taken label, a bad exception, a past date and more than
  50 shares. They are in `src/http/text.rs` and `src/daemon/grants.rs`.
- **Change and Share again** open the share page for that grant: the folder, the name and the
  agents stay, the end and the exceptions can change. Saving an ended grant with a new end
  makes it active again, as the spec says for an expired one. This also works for one ended
  with End now.
- **Making a hidden agent visible:** sharing turns on the switch for that contact. Ending the
  share does not turn it off again.
- **For** preselects the first agent the contact shows, the narrowest choice. If the contact
  cannot be asked within 3 seconds, the page says so and offers "all of Anna's agents".
- **The picker** starts at the folder typed into Folder, else at the home folder.
- **`POST /grants` without `expires`** shares for 30 days, as in the UI and the CLI. `null`
  means no end. `PATCH` without `expires` keeps the end. `askInReturn` is accepted and does
  nothing yet; it comes with `grant.ask` in M12.
- **Checks on a received grant beyond 1 to 4:** `from` is a valid agent name, `id` has the
  form `g-…`, `version` is at least 1, and `expires` and `issued` are times. A grant that fails
  them is answered with `bad_request`.
- **Both sides pull.** Either device of a pair can share, so after a new connection each side
  sends `grants.list` to the other, at most once a minute. These count toward the limit of 60
  per minute, as SPEC-STAGE2 says for every Stage 2 message. The Stage 1 test "the 61st
  request in a minute gets busy" therefore connects as a Stage 1 device now.
- **Grants end with their contact:** removing a contact deletes its grants. Deleting an own
  agent ends the grants it gives.
- **Received grants on the contact page:** only active ones are listed. An ended given grant
  stays listed for 30 days, as the spec says.
- **`klopf unshare`** on a share that has already ended says "… is no longer shared." again.
  `klopf extend` also makes an ended share active again.

## M9 Serving

Check from SPEC-STAGE2: a test client gets a file byte for byte. Every escape attempt of the
test list gets `not_found`.

New in M9:

- **Finding the file** (`src/daemon/serve.rs`): the shared folder is opened as a
  `cap_std::fs::Dir`, and every access goes through it. Each segment is looked up by reading
  its parent folder and comparing names byte for byte, so another letter case or another
  Unicode form never matches. Links are never followed, not even inside the folder. After
  opening, the handle is compared with the entry it was opened from, so a link put in its
  place in the meantime does not count. "Not shared" exceptions answer `not_found`.
- **`documents.list`:** one folder per request, sorted by name in byte order, pages of at
  most 500 entries or 49,152 bytes, with `next`. Links, hidden entries and names that break
  the rules are left out. `ask` marks entries at or below an "Ask me first" exception.
- **`documents.read`:** the whole file is read into memory, at most 10 MiB, then come the
  SHA-256 and a receipt signed with `klopf-receipt-1`. Receipt and outcome are stored in one
  transaction. On the same stream follow the `result`, the raw bytes and the requester's
  acknowledgement (`klopf-ack-1`, at most 30 seconds). At most two reads per contact at the
  same time, a third gets `busy` with `retryAfter` 2.
- **Repeats:** the same `id` after a served read gets the same receipt and the same bytes,
  after a change of the file `changed`, after an error the same error.
- **New error codes:** `no_grant`, `grant_expired` (both `after_new_grant`), `denied` and
  `changed` (`never`), with the sentences from the table in "Activity".
- **Events:** every list and every refusal (`no_grant`, `grant_expired`, `not_found`,
  `too_large`) is recorded on the serving side. The same event within 10 minutes raises a
  counter. Events are kept for 90 days.
- **The requesting side** (`src/daemon/documents.rs`): it never sends a path that breaks the
  rules, drops names from a list that break them, checks size, checksum and receipt against
  the request, signs the acknowledgement and keeps the receipt. It sends a document request
  only to a device whose `hello` lists `grants`.
- **`receipt.ack` as its own exchange** is answered with `result`.
- **Test client:** `examples/serve-check.rs`, for the check by hand below.

### 1. Automated

    cargo fmt --check && cargo clippy --all-targets && cargo test

Pass: no formatting diff, no clippy warning, and 250 tests pass, the 219 up to M8 included.
New:

- Unit tests, `src/daemon/serve.rs` (written before the code): `..`, an absolute path,
  backslashes, a segment with a dot in front, a dot file, `//` and a trailing `/`; links
  out of the folder (absolute, relative, through a linked folder) and links inside it (to a
  file, a folder, a hidden file); another letter case and another Unicode form of an exception
  and of a file; the wrong kind; a shared folder replaced by a link. Each gets nothing. Also:
  what a list shows and leaves out, pages after a name, the stop at 500 entries, and 10 MiB
  read against 10 MiB plus one byte.
- Unit tests, `src/store/documents.rs`: the event counter and its 10 minutes, the 90 days, a
  read stored once, the first acknowledgement counts.
- Unit tests, `src/proto/msg.rs`: the spec's examples for list, read, result, `receipt.ack`;
  `message.send` keeps its Stage 1 form; the four new codes and their `retry`.
- `tests/documents.rs`, two daemons:
  - every file arrives byte for byte; both sides keep the receipt and Ben's has Anna's
    acknowledgement; Ben's side records the lists
  - every escape attempt of the test list gets `not_found`, for a read and for a list; no
    list shows a link, a hidden entry or the dot file; Anna's side never sends such a path
  - 10 MiB are served, one byte more gets `too_large`
  - an "Ask me first" file answers `status` `needs_approval` (approvals come in M11)
  - the same `id` gives the same receipt, after a change `changed`, and a new `id` the new
    file; an error stays the answer to its `id`
  - a grant for `tax` used by another agent, through another agent of Ben's, or with an
    unknown ID gets `no_grant`; the same refusal raises its counter
  - an expired grant gets `grant_expired`, after the sweep `no_grant`; Share again works;
    End now gets `no_grant`
  - a list pages through 1,203 files: every name once, in byte order
  - a Stage 1 peer gets no document request
  - a third read at the same time gets `busy` with `retryAfter` 2
  - a stream cut in the middle of the bytes: the repeat with the same `id` delivers the file
    once, with one receipt
  - an acknowledgement as its own exchange: a forged one is refused, the right one is kept
  - 1,000 mutated document frames from a contact do not make Ben's daemon panic
- `tests/hello.rs`: the fuzz test also mutates `documents.list`, `documents.read` and
  `receipt.ack`

### 2. By hand: a test client reads Ben's folder

This uses Ben on 7557 from M8 with his agent `books`. Anna is not needed. The test client is
a third, temporary Klopf device named "Tester" that links with Ben by invite. Allow 5
minutes.

1. Stop Ben's daemon with Ctrl-C. Build and start it again:

       cargo build --release --bins --example serve-check
       ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 daemon

2. In a second terminal, create an invite on Ben:

       ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 invite

   Copy the line that starts with `klopf:`.

3. Start the test client, with the line from step 2 in quotes. `~/Desktop/klopf-m9` must not
   exist yet: the client makes the test folder there.

       ./target/release/examples/serve-check ~/Desktop/klopf-m9 "klopf:…"

   Pass: within half a minute it prints "Linked with Ben." and "Waiting up to 5 minutes for
   the share …".

4. In the second terminal, share the test folder with the client (the client prints the same
   command with the full path):

       ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 share ~/Desktop/klopf-m9/receipts --as m9 --with Tester/check --hide skip --hide Café --no-end

   Pass: it prints "Shared. …" and "1 file is left out because of its name." (that is
   `.env`).

5. Look at the client's terminal.

   Pass: within seconds it prints "The share arrived", then a list of lines that all start
   with `PASS`: 6 for the files (the list and 5 files byte for byte, up to 2.5 MB), 44 for
   the escape attempts (a read and a list each, among them `..`, `/etc/passwd`, the path of
   the secret beside the folder, backslashes, links out and in, `Skip/…` and `SKIP/…`, which
   the Mac's file system would find on its own, and `Café` written with a separate accent),
   and 2 more. The last two lines are "52 passed, 0 failed." and "PASS: every file arrived
   byte for byte, and every escape attempt got not_found."

6. Optional, the receipts on Ben's side:

       sqlite3 "file:/tmp/klopf-ben/klopf.sqlite?mode=ro" "SELECT count(*), sum(ack IS NOT NULL) FROM receipts WHERE direction = 'issued'"

   Pass: `5|5`: five files served, each confirmed by the client.

7. Clean up. End the share and remove Tester: on Ben's
   `http://klopf.localhost:7557/contacts` click **Tester**, then **Remove** and **Remove**
   again. That also deletes the share. Then delete the test folder:

       rm -rf ~/Desktop/klopf-m9

   I ran these steps myself on 7560 with my own data directory, over the public network:
   52 passed, 0 failed, and Ben's side had 5 receipts, all confirmed.

### Choices where the spec is silent

- **An expired grant.** Step 1 of the document steps asks for state `active`, step 2 checks
  the end by the clock. Read word for word, an expired grant gets `grant_expired` only until
  Ben's daemon marks it `expired`, which happens within a minute. After that it gets
  `no_grant`, like an ended one. This is how it is built. If `grant_expired` should stay the
  answer for an expired grant, step 1 has to say so.
- **Approvals come with M11.** Until then a read at or below an "Ask me first" exception
  answers `status` `needs_approval` and stores nothing, so a repeat asks again.
- **Stored outcomes:** a read stores its outcome, `receipt:<id>` or `error:<code>`, so a
  repeat with the same `id` never runs again. A list stores nothing, as the spec says.
  `message.send` stores only "done", as in Stage 1. `busy` is never stored.
- **A repeated served read** finds the file again with the grant's folder and its current
  "Not shared" exceptions, whatever the grant's state is now. If that fails, or the bytes
  differ, the answer is `changed`.
- **`after`** is compared with the names byte for byte; the serving side does not check it
  further. The requesting side sends only a name that passes the rules.
- **`next`** is set only when entries are left. A folder of exactly 500 entries ends with
  `null`. The 49,152 bytes are measured with the longest possible `next`.
- **The third read** gets `busy` after the checks of the grant and the file, so a request
  without a valid grant still gets `no_grant`. A read keeps its place until its
  acknowledgement arrives or 30 seconds pass. `busy` is not an event.
- **Events:** the path is kept only if it passes the rules. Merging counts on the row of the
  first event within 10 minutes. A read and a list refused for the same path share a row.
  Showing events in Activity comes with the file rows of Activity in M10.
- **Acknowledgements:** an acknowledgement as its own exchange is answered now; sending one
  again for 24 hours comes with the receipts in M11. A forged one gets `bad_request`, one
  for a request without a receipt `not_found`.
- **The requester's checks on a receipt:** every field of the body is compared with the
  request: `request`, `grant`, `server`, `client`, `from`, `to`, `do`, `path`, `size`,
  `sha256`. In a list it also drops a name twice, an unknown `kind`, and a `modified` that
  is no time; a folder has no size.
- **A name that is not UTF-8** is not shared and not listed.
- **The raw bytes** may take up to 120 seconds on the requesting side.
- **`request.args`** is now read according to its `do`. The frame of `message.send` stays
  exactly as in Stage 1, `"replyTo": null` included.
- **The expired grant stays as built.** Decided on 7 December 2026: after the sweep an
  expired grant gets `no_grant`, as described in the first item.

## M10 Fetching

Check from SPEC-STAGE2: Claude Code lists a folder, fetches a PDF and reads it. A program
renamed to `.pdf` is refused.

New in M10:

- **Fetches** (`src/daemon/fetches.rs`, `src/store/fetches.rs`): a fetch is checked locally
  first (`no_share`, `bad_path`), stored as `working` and run by one loop in the background.
  It tries for 24 hours with the backoff of the outbox. `needs_approval` waits 5 seconds,
  doubling, at most 5 minutes; `busy` waits `retryAfter`. `changed` starts the read once more
  with a new `id`; a second `changed` ends it. Any other error ends it.
- **The checks on arrival:** size and quota are checked before a byte is read, then the type,
  then the scanner if one is set. Only then is the file written to the inbox folder.
- **The type check** (`src/daemon/typecheck.rs`): the extension names the group, and the
  content, read with `infer`, must be what the extension says. A program is always refused.
  The groups "Documents and text", "Images" and "Code as plain text" are switched per
  contact; the first two are on for a new contact.
- **The inbox folder** (`src/daemon/inbox.rs`): `~/Klopf/<Contact>-<8 hex>/<agent>/<label>/
  <path>`, or the setting `inboxDir`. A file never overwrites another; the second one is
  named `invoice-114 (2).pdf`. Files get mode 0600 and the quarantine mark
  (`com.apple.quarantine` on macOS, as found in Verify first).
- **Quota:** `inboxQuotaMb`, 500 MB by default, per contact folder.
- **Scanner:** an optional `scan_command` in `config.json` (mode 0600 only), run without a
  shell, with `{file}` replaced. Only exit code 0 lets the file in. The settings show only
  whether a scanner is set, never the command.
- **API:** `GET /shares`, `POST /list`, `POST /fetches`, `GET /requests/{id}` (a message or
  a fetch), `GET /events`. `POST /messages` takes `ref`. `PATCH /contacts/{id}` takes
  `types`.
- **CLI:** `klopf ls --agent A contact/agent/label[/path]`, `klopf fetch --agent A
  contact/agent/label/path` (waits, then prints the local path), `klopf send --ref
  label/path`.
- **MCP:** `klopf_shares`, `klopf_list` and `klopf_fetch`, each with its fixed warning;
  `klopf_request` takes `ref_share` and `ref_path`; `klopf_status` also answers for a
  fetch. `klopf_ask_share` comes with M12, see Choices.
- **`ref` in messages:** on the wire `args.ref {label, path}`. The sender's agent must share
  that folder with the contact; the receiver checks the path rules (`bad_request`).
- **Web UI:** "Files from Anna" on the contact page, with the path, the space used, Copy, and
  the three type switches. File rows in Activity (fetched, served, listed, refused) and the
  filter Show: All, Messages, Files.
- **Skill:** `skills/klopf/SKILL.md` has a section "Files from shared folders".

### 1. Automated

    cargo fmt --check && cargo clippy --all-targets && cargo test

Pass: no formatting diff, no clippy warning, and 282 tests pass, the 250 up to M9 included.
New:

- Unit tests, `src/daemon/typecheck.rs` (written before the code): the extension after the
  last dot, in lower case; documents and images must be what their extension says; a program
  renamed to `.pdf` and an archive renamed to `.docx` are blocked; text must be UTF-8 without
  NUL and of no other type; code is text and off unless switched on; groups that are off and
  unknown extensions are blocked.
- Unit tests, `src/daemon/inbox.rs` (written before the code): the contact folder name; a
  file goes below the contact folder with modes 0600 and 0700; an existing file is never
  overwritten (`a (2).pdf`, `README (2)`); nothing is written outside the contact folder; a
  placed file carries the quarantine mark; the space used.
- Unit tests, `src/daemon/scanner.rs`: the command comes from `config.json`; exit 0 is clean
  and anything else is not; `{file}` is one argument without a shell; a scan that takes too
  long is not clean.
- Unit tests, `src/store/fetches.rs`: a fetch moves through its states, including the
  restart after `changed`; a fetch past its 24 hours expires.
- `tests/fetches.rs`, two daemons:
  - `tax` lists the folder and fetches a PDF byte for byte, with mode 0600 and the
    quarantine mark, at the path the spec gives
  - `no_share` and `bad_path` are answered before anything is sent; `/etc/passwd` is
    `bad_path`
  - a program renamed to `.pdf` gets `wrong_content` and nothing is kept
  - a full quota refuses before a byte is read
  - nothing is overwritten and nothing lands outside the contact folder; the quarantine
    folder is empty afterwards
  - a scanner that exits with 1 leaves no file; one that finds the file clean lets it in;
    the settings never show the command
  - a message with `ref` is fetched by the other agent with exactly the values it got; a
    `ref` to a label the agent does not share gets `no_share`, `../x.pdf` gets `bad_path`
  - the new API paths need the token
  - the file rows and the "Files from" section show what happened and escape names
- `src/mcp/mod.rs`: seven tools, the fixed warnings, the sentence for each state.

`changed` restarting a fetch is tested in the store, not between two daemons: changing a
file between the read and its repeat cannot be timed there.

### 2. By hand: Claude Code fetches a PDF from Ben

Ben on 7557 shares a folder with Anna's agent `tax`, as in M8. Claude Code is Anna's agent
`tax`, as in M5. Allow 10 minutes. The files arrive in `~/Klopf`, the default: this check
also answers the open item in "Verify first", whether a coding agent reads that folder
without extra permission.

1. Stop both daemons with Ctrl-C. Build and start them again, each in its own terminal:

       cargo build --release --bins
       ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 daemon
       ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 daemon

2. Make the folder Ben shares, with a real PDF and a program renamed to `.pdf`, in a third
   terminal:

       mkdir -p ~/Desktop/klopf-m10/receipts/2026/11
       cd ~/Desktop/klopf-m10/receipts/2026/11
       echo "Invoice 114: 42.00 EUR for printer paper" > invoice-114.txt
       cupsfilter invoice-114.txt > invoice-114.pdf 2>/dev/null
       rm invoice-114.txt
       cp /bin/ls invoice-115.pdf
       cd -

   Pass: `file ~/Desktop/klopf-m10/receipts/2026/11/*` says "PDF document" for 114 and
   "Mach-O" for 115.

3. Ben shares it with Anna's `tax` (if `books` or `tax` is missing, see step 3 of M8):

       ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 share ~/Desktop/klopf-m10/receipts --as receipts --with Anna/tax --days 7

   Pass: "Shared. …".

4. Connect Claude Code as Anna's `tax`, as in M5 (skip if it is still set up from then):

       claude mcp add klopf -- "$PWD/target/release/klopf" --data-dir /tmp/klopf-anna --port 7558 mcp --agent tax

   Start Claude Code in some project folder, not in `~/Klopf`, and run `/mcp`.

   Pass: `klopf` is connected with seven tools, among them `klopf_shares`, `klopf_list` and
   `klopf_fetch`.

5. Ask Claude Code:

   > Use klopf to see which folders Ben shares with me, then list the receipts folder for
   > November 2026.

   Pass: it calls `klopf_shares` and finds `receipts` from `ben/books`, then `klopf_list` with
   path `2026/11`, and names `invoice-114.pdf` and `invoice-115.pdf`.

6. Ask Claude Code:

   > Fetch invoice-114.pdf and tell me what it says.

   Pass: `klopf_fetch` answers `done` with a path like
   `/Users/you/Klopf/Ben-xxxxxxxx/books/receipts/2026/11/invoice-114.pdf`. Claude Code then
   reads the file and reports "Invoice 114: 42.00 EUR for printer paper".

   **Note for Verify first:** did Claude Code ask before reading the file, because it lies
   outside its project? Either answer passes this check, but note it: if it asks, the
   README must say how to allow `~/Klopf`.

7. Ask Claude Code:

   > Now fetch invoice-115.pdf.

   Pass: `klopf_fetch` answers `rejected`, error `wrong_content`, with the note "The file
   is not what its name says: what is in it is of another type. Nothing was kept." Nothing new is in the folder:

       ls ~/Klopf/Ben-*/books/receipts/2026/11/

   lists only `invoice-114.pdf`.

8. Look at the pages:
   - Anna's `http://klopf.localhost:7558/activity`, Show: **Files**. Pass: "tax fetched
     invoice-114.pdf from ben/books, receipts" marked **Fetched**, and the same for
     invoice-115.pdf marked **Not fetched** with "You do not accept this type of file from
     Ben." below it.
   - Anna's contact page for Ben. Pass: "Files from Ben are in /Users/you/Klopf/Ben-…. 1 MB of
     500 MB used." with **Copy**, and three switches: "Documents and text" and "Images" on,
     "Code as plain text" off.
   - Ben's `http://klopf.localhost:7557/activity`, Show: **Files**. Pass: Anna's lists and the
     two reads, each read marked **Confirmed**. Ben served both files; only Anna's side
     refuses the program.

9. Optional, the CLI instead of Claude Code:

       ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 ls --agent tax ben/books/receipts/2026/11
       ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 fetch --agent tax ben/books/receipts/2026/11/invoice-114.pdf
       ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 fetch --agent tax ben/books/receipts/2026/11/invoice-115.pdf

   Pass: two JSON lines; the path of `invoice-114 (2).pdf`, because the first is kept; and
   "Not fetched: You do not accept this type of file from Ben." with exit code 1.

10. Clean up:

        ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 unshare receipts --with Anna
        rm -r ~/Desktop/klopf-m10 ~/Klopf/Ben-*

    If `~/Klopf` did not exist before this check, `rm -r ~/Klopf` instead of the second part.
    In Claude Code, `claude mcp remove klopf` if you no longer need it.

I ran steps 2, 3 and 5 to 9 myself on 7560 and 7561, with a data directory and an inbox
folder of my own, over the public network. Instead of Claude Code I drove `klopf mcp` over
stdio with a small script: seven tools; `klopf_shares`, `klopf_list` and `klopf_fetch` as
above; `invoice-114.pdf` arrived with mode 0600 and `com.apple.quarantine` `0081;…;Klopf;`;
`invoice-115.pdf` got `type_blocked` with its note; `../outside.pdf` got "The path breaks the
path rules." The CLI gave the same. Ben's side had 4 receipts, all confirmed. Whether Claude
Code reads `~/Klopf` without asking is not checked: Claude Code may not be run here.

### Choices where the spec is silent

- **`klopf_ask_share` comes with M12.** The table names four MCP tools for M10, but
  `klopf_ask_share` needs `grant.ask`, which comes in M12. Decided on 7 December 2026.
- **`needs_update`:** a fetch from a device whose `hello` lists no `grants` ends at its first
  try with this local code and the sentence "… needs to update Klopf."
- **The `id` of a restarted fetch:** the agent keeps the `id` it got. The new wire `id` after
  `changed` is kept in the row as `changed:<id>`, which also marks the one restart as used.
- **Refusals on the serving side** get sentences of their own in Activity: "No share fits
  the request.", "The share has ended.", "There is no such file in the shared folder.",
  "The file is larger than 10 MB." (`refusal_reason` in `src/http/text.rs`).
- **Sentences the spec does not give:** the filter label "Show" with "All", "Messages",
  "Files", and "No files yet. Ask your agent to fetch one from a folder someone shares with
  you." when the filter finds nothing.
- **`PATCH /contacts/{id}`:** a field left out stays as it is. Before, a missing `nickname`
  removed the nickname.
- **Errors of `klopf_list` and `klopf ls`** use the same sentences as a fetch.
- **`klopf fetch` waits** until the fetch is done or ends, then prints the path. With Ctrl-C
  it stops waiting; the fetch goes on in the daemon.
- **File rows have no detail page yet.** The receipt detail comes with M11, as does sending
  an acknowledgement again for 24 hours.
- **The acknowledgement comes before the type check.** Anna confirms the bytes she got, then
  checks the type, so Ben's row reads **Confirmed** even for a file Anna refuses.
- **A fetch for a grant that has ended meanwhile** is still sent; Ben's side answers
  `no_grant`, which ends it with that sentence.
- **The skill** was extended now, so Claude Code learns the new tools with them.

## M11 Approvals and receipts

Check from SPEC-STAGE2: a file from an "Ask me first" folder arrives after one click. Its
exported receipt verifies on a computer that has only the file.

New in M11:

- **Approvals** (`src/store/approvals.rs`, `src/daemon/approvals.rs`): a read at or below an
  "Ask me first" exception stores an approval as the outcome of its request and answers
  `needs_approval`. A repeat while it waits gets the same `status`; after Allow once the read
  goes on, and its receipt says `"approved": true`; after Decline it gets `denied`; after the
  request's deadline `deadline_passed`. At most 20 wait per contact; the next read gets
  `busy` with `retryAfter` 60. Allow once covers that request only.
- **The deadline of a read** is now the fetch's own, 24 hours, so an approval waits as long
  as the fetch. Before, a read carried two minutes.
- **Waiting for you:** a card on top of Home, one row per approval, oldest first, with
  "Allow once" and "Decline". The Home link has a badge with the number, and the tab title
  counts it.
- **Receipts:** both sides keep them. The fetching side notes when its acknowledgement got
  through; one that did not is sent again as `receipt.ack` on its own, with the outbox
  backoff, for 24 hours (`src/daemon/acks.rs`).
- **Receipt page:** a fetched or served file row in Activity opens `/receipts/{id}`: file,
  size, checksum, time, "Signed by Ben's computer", "Confirmed by Anna's computer" or
  "Delivered, not confirmed", and **Export**.
- **Export and check** (`src/proto/receipt.rs`): `{ "body", "sig", "ack" }`. The check needs
  no daemon: the receipt must verify against `server` in the body, the acknowledgement
  against `client`.
- **API:** `GET /approvals`, `POST /approvals/{seq}/allow` and `/decline`, `GET /receipts`,
  `GET /receipts/{id}`. `GET /status` gains `approvals`.
- **CLI:** `klopf approvals`, `klopf allow <n>`, `klopf deny <n>`, `klopf receipts
  [--contact]`, `klopf receipt show <id> [--json]`, `klopf receipt verify <file>`.
- **Skill:** what `needs_approval` means, and not to fetch the same file again meanwhile.

### 1. Automated

    cargo fmt --check && cargo clippy --all-targets && cargo test

Pass: no formatting diff, no clippy warning, and 297 tests pass, the 282 up to M10 included.
New:

- Unit tests, `src/store/approvals.rs`: an approval is the outcome of its request once; at
  most 20 wait per contact, another contact has its own 20, a decided one makes room; a
  decision counts once and only before the deadline; expiry.
- Unit tests, `src/proto/receipt.rs`: a receipt with its acknowledgement verifies, also as a
  file and back; one changed byte in the body, the signature or the acknowledgement breaks
  it; a receipt signed by the client, an acknowledgement by the server, or a body that names
  Ben signed by someone else does not verify; a missing acknowledgement is reported; a grant
  or no base64 is "not a receipt".
- Unit test, `src/store/documents.rs`: an approval's outcome is replaced by the read's
  receipt or error, and only that outcome.
- `tests/approvals.rs`, two daemons:
  - an "Ask me first" file arrives after one click: the sentence "Anna's agent tax wants to
    read private/bank-2026.pdf from receipts.", the card, the badge and "(1) Klopf" on Ben's
    Home; Allow once as one form; the fetch ends `done` with the bytes; both receipts say
    `approved`; the next fetch of the same file asks again
  - Decline gives `denied`; a repeat while it waits makes no second approval; the same `id`
    for another path gets `bad_request`; a decision counts once; no answer until the deadline
    gives `deadline_passed`; a file outside the exception needs no one
  - the 21st waiting read gets `busy` with `retryAfter` 60
  - an ended share takes its approvals off Home, and they can no longer be allowed
  - an acknowledgement left out on the stream arrives as its own exchange, and Anna's side
    notes it arrived
  - the receipt page on both sides, the row's link, Export with its file name, and
    `klopf receipt verify` with an empty home and no environment: it passes, prints both
    device IDs and writes nothing; one changed byte fails
  - the new API paths and the form need the token

### 2. By hand: Ben allows one file, Anna checks the receipt

This uses Ben on 7557 and Anna on 7558 with the agents `books` and `tax`, as in M8 to M10.
Allow 10 minutes. The fetched file goes to `~/Klopf`, as in M10.

1. Stop both daemons with Ctrl-C. Build and start them again, each in its own terminal:

       cargo build --release --bins
       ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 daemon
       ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 daemon

2. In a third terminal, make a folder with an "Ask me first" part and share it:

       mkdir -p ~/Desktop/klopf-m11/statements/private
       echo "Bank statement 2026: 1,234.56 EUR" > /tmp/bank.txt
       cupsfilter /tmp/bank.txt > ~/Desktop/klopf-m11/statements/private/bank-2026.pdf 2>/dev/null
       cp ~/Desktop/klopf-m11/statements/private/bank-2026.pdf ~/Desktop/klopf-m11/statements/private/other.pdf
       ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 share ~/Desktop/klopf-m11/statements --as statements --with Anna/tax --ask private --days 7

   Pass: "Shared. …".

3. Open Ben's `http://klopf.localhost:7557/` in the browser. Then, in the third terminal,
   Anna's agent fetches the file. The command waits:

       ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 fetch --agent tax ben/books/statements/private/bank-2026.pdf

4. Look at Ben's Home. Do not reload.

   Pass: within seconds a card "Waiting for you" on top: "Anna's agent tax wants to read
   private/bank-2026.pdf from statements." with **Allow once** and **Decline**. The Home link
   has a badge 1, the tab title reads "(1) Klopf".

5. Click **Allow once**, once. Do it within a minute: Anna's side asks again after 5, 10,
   20, 40 seconds and so on, so a late click means a longer wait.

   Pass: the card says "Allowed once." and "Nothing waits for your OK."; the badge is gone.
   Within about 10 seconds the terminal of step 3 prints a path like
   `/Users/you/Klopf/Ben-xxxxxxxx/books/statements/private/bank-2026.pdf`.

6. Export the receipt on Anna's side. List her receipts and copy the first 16 characters of
   the newest line, the one for `bank-2026.pdf`:

       ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 receipts --contact ben
       cd /tmp && "$OLDPWD/target/release/klopf" --data-dir /tmp/klopf-anna --port 7558 receipt show <the 16 characters> --json && cd -

   Pass: the line reads "tax fetched bank-2026.pdf from ben/books, statements (…,
   Confirmed)", and the second command prints "Saved the receipt to
   klopf-receipt-<16 characters>.json."

7. Check it as on a computer that has only the file: an empty home, no Klopf data, no
   daemon, no settings.

       mkdir /tmp/klopf-m11-empty && cp /tmp/klopf-receipt-*.json /tmp/klopf-m11-empty/receipt.json
       env -i HOME=/tmp/klopf-m11-empty ./target/release/klopf receipt verify /tmp/klopf-m11-empty/receipt.json

   Pass: it prints the file `statements/private/bank-2026.pdf`, its size and checksum,
   "By hand: yes, the person allowed this read", "The receipt is signed by the serving
   device.", "The receiving device confirmed it.", the two device IDs and "Compare these IDs
   with the ones you know." Compare them: `klopf status` on each side prints its own
   Device ID; the serving device is Ben's, the receiving device Anna's.

   To use a real second computer instead: copy the binary and the JSON file there and run
   `./klopf receipt verify receipt.json`.

8. A changed receipt fails:

       python3 -c "import json,base64;f='/tmp/klopf-m11-empty/receipt.json';d=json.load(open(f));b=bytearray(base64.b64decode(d['body']));b[b.find(b'bank')]=66;d['body']=base64.b64encode(bytes(b)).decode();json.dump(d,open('/tmp/klopf-m11-empty/changed.json','w'))"
       env -i HOME=/tmp/klopf-m11-empty ./target/release/klopf receipt verify /tmp/klopf-m11-empty/changed.json

   Pass: "The receipt's signature does not match the serving device. Do not trust it." and
   exit code 1 (`echo $?`).

9. The receipt in the web UI: on Ben's `http://klopf.localhost:7557/activity`, Show:
   **Files**, click "anna/tax read bank-2026.pdf from statements".

   Pass: a page "Receipt" with file, size, checksum, time and receipt ID, "Signed by Ben's
   computer", "Confirmed by Anna's computer" and **Export**. Export downloads
   `klopf-receipt-<16 characters>.json`; `receipt verify` on that file passes as in step 7.

10. Optional, Decline and the CLI:

        ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 fetch --agent tax ben/books/statements/private/other.pdf

    In another terminal:

        ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 approvals
        ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 deny 2

    with the number the first command printed. Pass: the first prints "2  Anna's agent tax
    wants to read private/other.pdf from statements.", the second "Declined.", and within a
    minute the fetch ends with "Not fetched: Ben declined." and exit code 1.

11. Clean up:

        ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 unshare statements --with Anna
        rm -r ~/Desktop/klopf-m11 /tmp/klopf-m11-empty /tmp/klopf-receipt-*.json /tmp/bank.txt
        rm -r ~/Klopf/Ben-*/books/statements

I ran steps 2 to 9 myself on 7560 and 7561, with my own data directories and inbox folder,
over the public network: the card and the badge appeared, one click on Allow once, and the
fetch printed its path 15 seconds after it started. The exported receipt verified with
`env -i` and an empty home; with one changed byte it was refused with exit code 1. Ben's
receipt page showed both lines.

### Choices where the spec is silent

- **An allowed read checks the grant again.** The spec says the read "goes on with the last
  step". Before that last step, steps 1 to 5 run again: the grant must still be active and
  the file still shared and at most 10 MiB. A share ended after the click gets `no_grant`.
  Without this an ended share could still serve a file.
- **A repeat must ask for what was approved:** the same `id` with another path, grant or
  `from` gets `bad_request`, and nothing is stored for it.
- **Home shows only approvals whose share is still active.** Allow once on one whose share
  ended answers "There is no waiting approval with that number."
- **`denied` is not recorded as an event**: the person's own decision is not a refusal of
  the contact. `busy` for the 21st approval is not stored, as every `busy`.
- **Sentences the spec does not give:** "Allowed once.", "Declined.", "Nothing waits for your
  OK.", "There is no waiting approval with that number.", the labels of the receipt page
  (File, Size, Checksum (SHA-256), Time, Receipt ID), and the lines of `klopf receipt verify`.
  They are in `src/http/text.rs`.
- **The export** of `klopf receipt show <id> --json` goes to `klopf-receipt-<first 16 of the
  ID>.json` in the current folder and never overwrites a file. Export in the web UI
  downloads the same name. A receipt ID can be given by its first 8 or more characters.
- **`klopf receipt verify` fails without an acknowledgement**, with "The receipt verifies, but
  the receiving device has not confirmed it." and exit code 1, because it can check only one
  of the two signatures. `klopf receipt show` says the same and exits with 0.
- **Device IDs** in `receipt verify` are hex, as `klopf status` and the contact page show
  them.
- **Sending an acknowledgement again:** the tries are counted in memory, so after a restart
  each open one is tried once more. One the other side refuses (`not_found`, `bad_request`)
  is not sent again. On the fetching side `acked_at` now means "arrived at the other side".
- **A test switch:** `Shared::skip_ack_on_stream` leaves the acknowledgement out of the
  stream, so the test can see it arrive on its own. Nothing sets it outside the tests.
- **`GET /status`** gains `approvals` now; `held`, `asks` and `endingGrants` come with M12.
- **Approvals are not rows in Activity**: the table in "Activity" does not list them, and
  the allowed read appears there as a served file.

## M12 Asking, holding, PIN

Check from SPEC-STAGE2: a held message leaves only after Send. An invite with a PIN links
only with the right digits, and three wrong tries end it. A share that ends within 3 days
shows on Home.

New in M12:

- **The PIN check** (`src/proto/pin.rs`, `src/daemon/pin.rs`): SPAKE2 with `Ed25519Group`,
  the six digits as the password, both device IDs as identities, A first; then
  confirmations with HMAC-SHA256 that name both devices. B, the side that created the PIN,
  answers `pin.start` and `pin.confirm`; A, the side whose person types it, starts.
- **Invites with a PIN:** "Create invite with PIN" on Home, `klopf invite --pin`,
  `POST /invites` with `{"pin": true}`. The knock with such an invite reserves it for that
  device for 10 minutes and answers `pin`; the person then types the digits. Three wrong
  tries end the invite, and Ben's Home says "Someone tried a wrong PIN three times. …". A
  device without the PIN check is declined, and Ben's Home tells him it needs to update.
- **A PIN for a contact:** "Verify with a PIN" on the contact page, `klopf pin <contact>`;
  the other side types it under "Enter a PIN" or runs `klopf verify <contact> --pin
  <digits>`. Both sides then show a check mark and "Verified with a PIN on …".
- **`verified_only`:** with it on, sharing with an unverified contact answers "Verify Anna
  first." (`PUT /settings` with `{"verifiedOnly": true}`).
- **Asking for a folder** (`grant.ask`, `src/daemon/asks.rs`): `POST /asks`, `klopf ask`,
  the MCP tool `klopf_ask_share`, the button "Ask for a folder" and the checkbox "Ask Anna
  for a folder in return" on the share page. It travels like a message. On the other side
  it shows on Home and on the contact page with "Share a folder" and "Dismiss"; sharing
  with that agent marks it answered.
- **The hold switch** "Ask me before anything is sent to Ben" on the contact page: messages
  and asks of own agents wait as `held` under "Waiting for you" with **Send** and
  **Discard**, and in Activity. Lists and reads still go out, but only with names Ben's
  side listed; anything else ends `not_listed` without a frame. Agents hidden from Ben
  cannot send to him at all (`agent_hidden`). `klopf held`, `klopf release`, `klopf discard`.
- **The reminder:** a share that ends within 3 days shows under "Waiting for you" with
  "Extend by 30 days" and "Let it end".
- **API:** `GET /asks`, `POST /asks`, `POST /asks/{seq}/dismiss`, `GET /held`,
  `POST /messages/{seq}/send|discard`, `POST /asks/{seq}/send|discard`,
  `POST /contacts/{id}/pin`, `POST /contacts/{id}/verify`. `GET /status` gains `held`,
  `asks` and `endingGrants`; `GET /requests/{id}` also knows asks. `POST /link` can answer
  `pin_needed`.
- **Store:** migration v8 adds the PIN columns to `invites`, `verified_at` and
  `hold_outgoing` to `contacts`, `reminder_dismissed` to `grants`, and the tables `pins` and
  `asks`.
- **Skill:** `klopf_ask_share`, the state `held`, PIN invites, `klopf held`.

### 1. Automated

    cargo fmt --check && cargo clippy --all-targets && cargo test

Pass: no formatting diff, no clippy warning, and 335 tests pass, the 297 up to M11
included. Two older tests changed: the MCP tool list has eight tools now, and the answer to
an unknown ID reads "There is no outgoing message, fetch or ask with that ID." New:

- Unit tests, `src/proto/pin.rs`: the right PIN gives both sides the same key and the
  confirmations pass; a wrong PIN, a wrong confirmation, swapped device IDs, and a device
  in the middle with its own key each fail; malformed messages; the digits and their
  spacing; the key never shows in debug output.
- Unit tests, `src/store/pins.rs` and `src/store/asks.rs`: an invite PIN is open only to
  the device that reserved it; three wrong tries end it; the right one links and verifies;
  a PIN invite is never used without the check; a contact PIN replaces the old one, ends
  after three tries, needs an accepted contact and goes with the contact; an outdated knock
  is noted. Asks: one open per pair of agents, at most five per contact, a repeat, dismiss,
  answer, and a held ask with Send and Discard.
- `tests/pin.rs`, three daemons:
  - an invite with a PIN links with the right digits (typed with a space too) after one
    wrong try, both sides verified, Home keeps the PIN field after a reload; the used
    invite does not link a third device
  - three wrong tries end the invite; even the right digits do not open it afterwards;
    Ben's Home says so
  - a contact PIN through the API: no PIN yet, a wrong one with "2 tries left", five digits
    refused, the right one verifies both sides, used once; three wrong tries end it
  - Mallory puts her own device into the invite, reserves Ben's invite for herself, and
    passes Anna's `pin.start` and `pin.confirm` on to Ben: Anna types Ben's PIN and gets
    "not right", nobody is linked or verified
  - `verified_only` refuses a share with "Verify Anna first." until the PIN check
  - a device without the PIN check is declined, Ben's Home notes it, the invite stays open
- `tests/asks.rs`, two daemons:
  - an ask arrives, shows escaped on Ben's Home, counts in `/status`; a second one is
    rejected with "Ben has an open ask from you already. …"; Dismiss
  - an ask followed by a share is answered, and the share reaches Anna
  - an ask to a hidden agent gets the same answer as one to a missing agent; a note of 281
    bytes is refused
  - a held message leaves only after Send, shows on Home and in Activity; Discard ends it
    `rejected` with "You discarded it."; turning the switch off releases nothing
  - a held ask leaves only after Send
  - a hidden agent cannot send or ask with the switch on
  - with the switch on, three paths Ben never listed end `not_listed`, Ben's side sees none
    of their names and serves nothing; a listed path deeper down works
  - the reminder for a share ending in 2 days and in 1 day, Let it end, Extend by 30 days
  - the new API paths need the token; a hostile note and message text are escaped on five
    pages; 1,000 mutated `grant.ask` and PIN frames never panic the daemon
- `tests/agent_access.rs`: `klopf_ask_share` over MCP, `klopf_status` with `kind` `ask`,
  and `held` with its sentence from `klopf_request` and `klopf_status`.

### 2. By hand

This uses Ben on 7557 and Anna on 7558 with the agents `books` and `tax`, as in M8 to M11,
and a new third device, Carl, on 7559 for the PIN invite. Allow 15 minutes.

**Start**

1. Stop both daemons with Ctrl-C. Build, then start each daemon in its own terminal:

       cargo build --release --bins
       ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 daemon
       ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 daemon
       ./target/release/klopf --data-dir /tmp/klopf-carl --port 7559 daemon

2. Open `http://klopf.localhost:7559/` and finish Carl's setup: name `Carl`, computer
   `Laptop`.

**A. An invite with a PIN: three wrong tries end it**

3. In a fourth terminal, Ben creates an invite with a PIN:

       ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 invite --pin

   Pass: the two invite lines, "Valid for 24 hours. Works once.", and a line
   "PIN: 123 456. Tell it by phone. Do not send it in the same chat." with six digits.

4. Carl uses the text line (the one that starts with `klopf:`) and types a wrong PIN three
   times. Use `000000`; if Ben's PIN happens to be 000 000, use `111111`:

       ./target/release/klopf --data-dir /tmp/klopf-carl --port 7559 link "klopf:…"

   Pass: "This invite needs a PIN.", then after each try "That PIN is not right. 2 tries
   left.", "That PIN is not right. 1 try left." and "This invite has ended. Ask for a new
   one." The command ends with exit code 1 (`echo $?`).

5. Open Ben's `http://klopf.localhost:7557/` and wait up to a minute (reload once).

   Pass: under the invite card: "Someone tried a wrong PIN three times. Create a new invite
   and hand it over another way." `klopf contacts` on Carl's side lists nobody, and Ben's
   contacts do not list Carl.

**B. The right digits link and verify, in the web UI**

6. On Ben's Home click **Create invite with PIN**. Pass: the invite with "PIN: … Tell it by
   phone. Do not send it in the same chat." Copy the text line with **Copy**.

7. On Carl's `http://klopf.localhost:7559/` paste it under "Got a link?" and click **Link**.

   Pass: "This invite needs a PIN." with a field "PIN" and **Check**. Reload the page: the
   field is still there.

8. Type one wrong PIN and click **Check**. Pass: "That PIN is not right. 2 tries left."
   Type the right six digits (with or without the space) and click **Check**.

   Pass: "You are linked with Ben." On Carl's Contacts page Ben has a check mark; Ben's
   contact page on Carl's side says "Verified with a PIN on 7 December 2026" (today's
   date). Ben's side shows the same for Carl.

**C. A held message leaves only after Send**

9. Make sure Anna's `tax` is visible to Ben (the switch lets only such agents send):

       ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 agent show tax --to ben

10. On Anna's `http://klopf.localhost:7558/contacts`, open Ben and tick **Ask me before
    anything is sent to Ben**. Pass: it saves; the line below reads "Messages from your
    agents wait until you click Send."

11. Anna's agent sends:

        ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 send --from tax ben/books "Do you have the November receipts?"
        ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 inbox --agent books

    Pass: the first prints "Waiting for your OK"; the second prints nothing: Ben got
    nothing.

12. Open Anna's Home `http://klopf.localhost:7558/`.

    Pass: "Waiting for you" shows "tax wants to send a message to ben/books" with the full
    text and **Send** and **Discard**; the Home link has a badge. In Activity the message
    reads "Waiting for your OK".

13. Click **Send**, then run the inbox command of step 11 again.

    Pass: "Sent." and the card is empty; Ben's inbox prints the message as one JSON line.

14. The same for an ask, in the terminal:

        ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 ask --from tax ben/books "A folder for the 2026 receipts, please."
        ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 held
        ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 discard a1

    with the number `held` printed (`a` and a number). Pass: "Waiting for your OK", then
    "a1  tax wants to ask ben/books for a folder" with the note below, then "You discarded
    it."

15. Untick **Ask me before anything is sent to Ben** on Anna's contact page for Ben.

**D. An ask arrives, and a share that ends soon**

16. Anna's agent asks again, now without the switch:

        ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 ask --from tax ben/books "A folder for the 2026 receipts, please."

    Pass: "Asked. The other person decides." On Ben's Home: "Anna's agent tax asks books for
    a folder." with the note, **Share a folder** and **Dismiss**.

17. Ben shares a folder with Anna for two days:

        mkdir -p ~/Desktop/klopf-m12/notes && echo "Notes" > ~/Desktop/klopf-m12/notes/a.txt
        ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 share ~/Desktop/klopf-m12/notes --as notes --with Anna/tax --days 2

    Pass: "Shared. …" and on Ben's Home, under "Waiting for you": "The folder notes for Anna
    ends in 2 days." with the date and **Extend by 30 days** and **Let it end**. The ask of
    step 16 is gone: the share answered it.

18. Click **Extend by 30 days**. Pass: the row goes; `klopf shares` on Ben's side shows
    `notes` until a date 30 days from today.

19. Optional, verify Anna with a PIN:

        ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 pin anna
        ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 verify ben --pin 123456

    with the digits the first printed. Pass: "PIN: … Tell it by phone." and "Ben is
    verified."; both contact pages show the check mark.

20. Clean up:

        ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 unshare notes --with Anna
        rm -r ~/Desktop/klopf-m12

    Stop Carl's daemon with Ctrl-C and remove `/tmp/klopf-carl`.

I ran A, C and D myself on 7560 and 7561 with my own data directories, over the public
network, and B in the browser pane with the PIN typed through the web form: three wrong
tries ended the invite and Ben's Home said so within a minute; the next invite linked with
the right digits and both sides showed "verified"; the held message reached Ben only after
`klopf release`; the ask showed on Ben's Home and the 2-day share showed its reminder.

### Choices where the spec is silent

Your answers from 7 December 2026:

- **The PIN sentence on the knocking side** is only "This invite needs a PIN." with the
  field.
- **Each side counts the tries.** A counts its own and shows 3 minus them. B counts an
  unfinished run as wrong as soon as the next `pin.start` arrives, else after 60 seconds.
  So Ben's note about three wrong tries can appear up to a minute after the third.
- **Storage:** migration v8 with own columns in `invites` and `grants`.

Mine:

- **The open PIN of an invite** lives in the columns of `invites` (PIN, tries, reservation,
  failure); `pins` holds only the PINs for contacts, and its `invite_hash` stays empty.
  `asks` gets a column `error` for the code of a rejected ask.
- **A's side keeps two things in memory:** its tries per device, and which knocks wait for
  a PIN. After a restart the tries start again at 3 (B's count still ends the PIN), and the
  daemon knocks at once with every invite it still holds, so Home shows the field again.
- **The invite flow on A's side:** knock with the invite (it renews the reservation), run
  the check, then knock once more to get B's card. A reservation lasts 10 minutes; a
  second device that knocks with a reserved invite is treated as a plain knock.
- **A repeated `pin.confirm`** within the 60 seconds gets the same answer.
- **After an invite with a PIN**, the web page says "You are linked with Ben." with "Choose
  what Ben can see", as after any invite, instead of "Ben is verified."
- **Hold switch and hidden agents** also apply to lists and fetches: an agent hidden from
  Ben cannot list or fetch from him while the switch is on. For listed paths the daemon
  lists the folders on the way itself, at most 20 pages per folder, and keeps the names 10
  minutes in memory.
- **"Ask Anna for a folder in return"** is not sent when the share is for all of Anna's
  agents: there is no single agent to ask.
- **`klopf_ask_share`** returns the whole ask (`id`, `state`, `to`, `reason`), not only
  `id` and `state`. `done` for an ask means it arrived.
- **`klopf held`** numbers items `m<n>` for messages and `a<n>` for asks, since the two have
  their own numbers. `klopf verify` exits with 1 unless the contact is verified.
- **`verified_only`** has no switch in the web UI: the spec names no place or sentence for
  one. It is set through `PUT /settings`.
- **API status codes:** `agent_hidden` is 403 for messages and asks; `verified_only` is 409.
- **Sentences the spec does not give**, in `src/http/text.rs`: "PIN: … Tell it by phone."
  (for a contact, where there is no chat), "Anna has no open PIN for you. …", "That PIN is
  not right, and it has ended. …", "Ben is verified.", "You have not verified Anna yet.",
  "Asked. The other person decides.", "Dismissed.", "Ben has an open ask from you already.
  Klopf sends no second one.", "Nothing waits for your OK.", "There is no held item with
  that number.", "There is no open ask with that number.", the reasons `not_listed` and
  `agent_hidden`, "ends today" and "ends in 1 day", and the link "This invite needs a PIN."
  under a waiting knock on the Contacts page.

## After M12: `klopf agents` and `klopf request`

Not a milestone of the spec. Two CLI commands so that an agent without MCP needs the local
API for nothing it may do itself, and two places where SPEC-STAGE2 now says what the code
does.

New:

- **`klopf agents <contact>`:** the agents a contact shows you, one JSON line each with
  `to` and `description`, as `klopf_contacts` gives them. None: no output, and "Ben shows
  you no agents yet." on stderr.
- **`klopf request <id>`:** the state of an own message, fetch or ask as one JSON line, as
  `GET /requests/{id}` returns it.
- **Fix:** `GET /requests/{id}` wrote `kind` twice for a fetch. The own client could not
  read that, so `klopf_status` for a fetch and `klopf fetch` on a file that waits for an OK
  failed. `kind` now appears once.
- **SPEC-STAGE2:** `POST /link` answers `pin_needed` in `outcome`; local error codes come
  as `code` next to `error`. The CLI table and the tests name the two commands.
- **Skill, API reference, README:** the two commands instead of the API.

### 1. Automated

    cargo fmt --check && cargo clippy --all-targets && cargo test

Pass: no formatting diff, no clippy warning, and 347 tests pass, the 343 before included.
New:

- `tests/agent_access.rs`: `cli_agents_lists_what_a_contact_shows` (only the visible
  agent, a `to` that `klopf send` takes, a device ID prefix, none shown, an unknown
  contact, the contact offline) and `cli_request_shows_a_message_and_an_ask`.
- `tests/fetches.rs`: `klopf_request_shows_a_fetch`, with `kind` once.
- `src/http/files.rs`: `a_request_names_its_kind_once_and_reads_back`.

### 2. By hand

Ben on 7557 and Anna on 7558 with the agents `books` (visible to Anna) and `tax`, as
before. Allow 5 minutes. `B` and `A` below are two shell functions, for Ben's and Anna's
`klopf`; they work in zsh and bash:

    B() { ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 "$@"; }
    A() { ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 "$@"; }

1. Stop both daemons with Ctrl-C. Build and start them again, each in its own terminal:

       cargo build --release --bins
       ./target/release/klopf --data-dir /tmp/klopf-ben --port 7557 daemon
       ./target/release/klopf --data-dir /tmp/klopf-anna --port 7558 daemon

2. In a third terminal, define `B` and `A` as above, then:

       A agents ben

   Pass: one line `{"to":"ben/books","description":"…"}`, and `echo $?` prints 0.

3. A message and its state:

       A send --from tax ben/books "Check of klopf request"
       A request <the ID it printed>

   Pass: one JSON line with `"kind":"message"` and `"state":"done"`.

4. A fetch that waits for Ben's OK. Ben shares a folder with an "Ask me first" part:

       mkdir -p ~/Desktop/klopf-cli/notes/private
       echo "A note for the check." > ~/Desktop/klopf-cli/notes/private/note.txt
       B share ~/Desktop/klopf-cli/notes --as notes --with Anna/tax --ask private --days 1
       A fetch --agent tax ben/books/notes/private/note.txt

   Pass: the fetch does not end; stderr shows one line that ends with `ID 01…`. Copy that
   ID, then stop the fetch with Ctrl-C.

5. Its state while it waits:

       A request <the fetch ID>

   Pass: one JSON line with `"kind":"fetch"` once and `"state":"needs_approval"`.

6. Ben allows it, and Anna looks again:

       B approvals
       B allow <the number it shows>
       A request <the fetch ID>

   Pass: within about a minute, `"state":"done"` and a `path` under `~/Klopf/`; `cat` on
   that path prints "A note for the check." Klopf asks Ben's computer again after 5
   seconds, then after twice as long each time, so the state may stay `needs_approval` for
   a while after `allow`: run `A request` again until it says `done`.

7. No agents shown, and an unknown ID. Ben hides `books` from Anna for a moment. If the
   first line answers that `books` is visible to all contacts, skip the `agent` lines and
   check only `request`:

       B agent hide books --from Anna
       A agents ben
       A request 01NOSUCHID0000000000000000
       B agent show books --to Anna

   Pass: `agents` prints nothing on stdout and "Ben shows you no agents yet." on stderr;
   `request` prints "There is no outgoing message, fetch or ask with that ID." and exits
   with 1.

8. Clean up:

       B unshare notes --with Anna
       rm -r ~/Desktop/klopf-cli

Run on 7 December 2026 with two scratch daemons over the real network: steps 2 to 7 passed
as written. After `allow` the fetch was `done` 35 seconds later, Ben's computer having been
offline in between. `klopf agents ben` with Ben offline printed "Ben's computer is not
reachable right now." and exited with 1.

### Choices where the spec is silent

- **The command names** `agents` and `request` follow the API paths
  `/contacts/{id}/agents` and `/requests/{id}`. `klopf agents ben` lists Ben's agents;
  `klopf agent add` and the other `agent` commands stay for your own.
- **`klopf request` exits with 0** for every state, `rejected` included: the command
  worked, and the state is in the JSON. Only an unknown ID or an unreachable daemon exits
  with 1.

## Two paths for an agent: MCP alone, or the skill with the CLI alone

Not a milestone of the spec. SPEC-STAGE2 now says that an agent can work with MCP alone,
or with the skill and the CLI alone, and lists the CLI command for each MCP tool. The one
tool without a CLI command was `klopf_shares`.

New:

- **`klopf shares --agent <name>`:** prints what `klopf_shares` gives this agent, as one
  JSON line. Not together with `--received`.
- **SPEC-STAGE2:** the section "Two paths for an agent" with the table, a CLI row and a
  test bullet.
- **Skill and README:** the table, and that either path is enough. The skill is optional
  for an agent connected over MCP.

### 1. Automated

    cargo fmt --check && cargo clippy --all-targets && cargo test

Pass: no formatting diff, no clippy warning, and 351 tests pass, the 347 before included.
New:

- `tests/two_paths.rs`: every MCP tool has a row in the table, every CLI command and
  option of the table exists, and the skill names every tool and every command and has
  both sections with the rules. A new MCP tool without a CLI command fails the first test.
- `tests/fetches.rs`: `klopf_shares_agent_prints_what_klopf_shares_gives`, for a received
  share, a given one and an agent with none, and the refusal of `--received` with it.

### 2. By hand

Ben on 7557 and Anna on 7558 with `books` and `tax`, and the functions `B` and `A` from the
section before. Allow 3 minutes.

1. Build again and restart both daemons, as in the section before.

2. Ben shares a folder with `tax`, and both sides look:

       mkdir -p ~/Desktop/klopf-two && echo "Two paths." > ~/Desktop/klopf-two/note.txt
       B share ~/Desktop/klopf-two --as two --with Anna/tax
       A shares --agent tax
       B shares --agent books

   Pass: Anna's line has `"received":[{"from":"ben/books","share":"two",...}]`; Ben's
   line has under `given` an entry with `"share":"two"` and the folder's path.

3. The two options together:

       A shares --agent tax --received

   Pass: an error from the CLI that the two cannot be used together, exit code 2.

4. Clean up:

       B unshare two --with Anna
       rm -r ~/Desktop/klopf-two

5. Optional, with Claude Code on Anna's side and **without** the skill (move
   `~/.claude/skills/klopf` away for this): connect with
   `claude mcp add klopf -- klopf mcp --agent tax` and ask "What does Ben share with me?".
   Pass: Claude calls `klopf_shares` and names the folder. Put the skill back afterwards.

I ran the automated part. I did not run the by-hand steps; the tests drive the real
`klopf` binary against two daemons for the same calls.

### Choices where the spec is silent

- **`--agent` on `klopf shares`** instead of a new command: it is the same list, seen by
  one agent and printed as JSON, as `klopf ls` and `klopf inbox` print theirs.
- **The table lives in the test as well.** The test compares it with the MCP server's tool
  list, so it cannot drift from the code; it cannot read the spec's table itself.

## M14 Groundwork (Stage 3)

SPEC-STAGE3, M14: the migration step, `inbox_pos` as the inbox cursor, the shape of
"When a message arrives" in API and CLI without any effect yet, and a deadline per message.

New:

- **Schema version 9:** the new columns of `agents`, the table `runs`,
  `messages.inbox_pos`, `contacts.hold_incoming`, the event kinds `command_changed` and
  `command_paused`, and the setting `notify_waiting`, on by default. Existing incoming
  messages keep their place: `inbox_pos` equals `seq`, so the stored cursors stay right.
- **Inbox cursor over `inbox_pos`:** an inbox item gains `pos` and `deadline`, and `after`
  of `GET /inbox` counts in `pos`. This is your decision of 8 December 2026, now also in
  SPEC-STAGE3.
- **`onMessage`:** `GET /api/agents` shows it for every agent, `POST /api/agents` takes
  it, and `PUT /api/agents/{name}/on-message` changes it. The errors are `bad_command`,
  `bad_cwd` and `not_verified`. The CLI has `klopf agent add <name> --notify` or
  `--on-message ... -- <command>`, and `klopf agent set <name> --nothing`, `--notify` or
  `--on-message`. Nothing reacts to the level yet: notices come with M15, commands with
  M16.
- **Deadline:** `klopf send --deadline 30m` (`m`, `h`, `d`; 1 minute to 24 hours),
  `deadlineMinutes` in `POST /api/messages`, and `deadline_minutes` in `klopf_request`. A
  held message starts its deadline at Send, with the length the sender chose.
- **Skill, API reference, README:** `--deadline`, `pos` and `deadline` in inbox items, and
  `PUT /agents/{name}/on-message` marked as the user's decision.

### 1. Automated

    cargo fmt --check && cargo clippy --all-targets && cargo test

Pass: no formatting diff, no clippy warning, and 365 tests pass, the 351 of Stage 2
included. New:

- `src/store/mod.rs`: `migrates_a_stage_2_store_to_stage_3`. A version 8 store with
  messages, a cursor and an event gets `inbox_pos = seq` and keeps its cursor and its
  event. New positions start above every `seq`, and `notify_waiting` is on.
- `src/store/messages.rs`: `a_message_that_enters_the_inbox_later_is_not_skipped`. A
  message whose `seq` is below the cursor but enters the inbox later is returned, once,
  and positions never repeat.
- `src/store/agents.rs`: `on_message_round_trip`.
- `src/daemon/agents.rs`: the limits of a command (32 arguments, 4,096 bytes, a program,
  no NUL byte) and of a folder (absolute, exists, a directory).
- `src/client.rs`: `--deadline` from `1m` to `24h` or `1d`. `0m`, `1441m`, `25h`, a number
  without a unit, a sign and other characters are refused.
- `tests/on_message.rs`:
  - a new agent and one that registers itself have `nothing`;
  - each wrong command, folder, minutes and trigger is refused and nothing is stored;
  - an unverified contact and one that only knocked are refused, and a verified one is
    accepted;
  - another level keeps the command;
  - the new path rejects a call without the token;
  - `klopf agent add` and `set`, with arguments passed as given and no shell;
  - `deadlineMinutes` 0, 1,441 and -5 are refused, and 30 is accepted;
  - the receiver sees `deadline` and `pos`, and `after` counts in `pos`;
  - `klopf send --deadline`;
  - a held message's deadline starts at Send;
  - a one-minute deadline to an offline contact;
  - no MCP tool names or takes anything of the person's settings.
- `tests/two_paths.rs`: `--deadline` is in the row of `klopf_request`.

### 2. By hand

Ben on 7557 and Anna on 7558 with the agents `books` (visible to Anna) and `tax`, and the
functions `B` and `A` as in "After M12". Allow 10 minutes.

1. **Keep a copy of Stage 2.** The new build updates the store, and a Stage 2 build would
   not see messages stored after that. Stop both daemons with Ctrl-C, then:

       cp -R /tmp/klopf-ben /tmp/klopf-ben-stage2
       cp -R /tmp/klopf-anna /tmp/klopf-anna-stage2
       git switch stage-3
       cargo build --release --bins

   Start both daemons again, each in its own terminal, as in "After M12".

2. **The update kept everything.**

       A inbox --agent tax
       B status

   Pass: Anna's inbox prints nothing (what was read stays read). `B status` works. In the
   web UI, Activity shows the old conversations.

3. **A deadline the receiver sees.**

       B send --from books --deadline 30m anna/tax "Please look at this within half an hour."
       A inbox --agent tax

   Pass: Ben sees "Delivered to anna/tax." Anna's line has `"deadline"` about 30 minutes
   from now (in UTC) and a `"pos"`.

4. **Deadlines that are refused.**

       B send --from books --deadline 0m anna/tax "x"
       B send --from books --deadline 25h anna/tax "x"
       B send --from books --deadline 30 anna/tax "x"

   Pass: each prints "Choose a deadline of 1 minute to 24 hours, for example 30m, 2h or
   1d." and exits with code 1. Nothing appears in Activity.

5. **The milestone check: one minute to an offline contact.** Stop Anna's daemon with
   Ctrl-C. Then:

       B send --from books --deadline 1m anna/tax "Only for one minute."

   Ben sees "Waiting. Anna's computer is offline. Klopf keeps trying until 14:31." with the
   time one minute from now, and an ID. Note the ID, wait 70 seconds, then:

       B request <ID>

   Pass: `"state":"expired"`, and in Ben's Activity the message says "Gave up at its
   deadline". Start Anna's daemon again and run `A inbox --agent tax`: it prints nothing,
   so the message never arrived.

6. **"When a message arrives" has a shape but no effect yet.**

       A agent set tax --notify
       A agent set tax --on-message -- touch /tmp/klopf-m14-ran
       curl -s -H "Authorization: Bearer $(cat /tmp/klopf-anna/api-token)" http://127.0.0.1:7558/api/agents

   Pass: the first command prints "You get a notice when tax has a new message.", the
   second "tax runs a command when a message arrives.". In the JSON, `tax` has
   `"onMessage":{"level":"command","command":["touch","/tmp/klopf-m14-ran"],...}` with
   your home directory as `cwd`, `"triggers":{"own":true,"contacts":[]}` and
   `"runMinutes":15`.

7. **Only a verified contact can start it.**

       A agent set tax --on-message --from Ben -- touch /tmp/klopf-m14-ran

   Pass, if Ben is not verified on Anna's side: "Only a contact you verified with a PIN
   can start the command." and exit code 1. If he is verified (from the M12 check), the
   command is accepted and `GET /api/agents` lists Ben's device ID under `contacts`.

8. **Nothing runs yet.**

       B send --from books anna/tax "Does anything start?"
       ls /tmp/klopf-m14-ran

   Pass: delivered. `ls` reports that there is no such file, and no notice appears.

9. Set it back: `A agent set tax --nothing`, which prints "Messages for tax wait in its
   inbox."

I ran the automated part. I did not run the by-hand steps; the tests drive the real
`klopf` binary and the API against two daemons for the same calls.

### Choices where the spec is silent

- **What `PUT /on-message` replaces.** Each of command, folder, triggers and minutes that
  is given changes alone; what is left out stays. (Changed after the review of Stage 3:
  before, a new command reset the other three to their defaults.) A change of level keeps
  the command, so the person can switch back. The level `command` without any stored
  command is `bad_command`.
- **The default folder** is resolved to the home directory when the command is stored,
  so `GET` shows the real path.
- **Contacts in `triggers`** are named like everywhere else: device ID, nickname, name or
  ID prefix. They are stored as device IDs, and a contact named twice is stored once.
  - An unknown contact gets 404, and an ambiguous one 409, both without a code.
  - A device that is not an accepted contact gets 409 with "Only a linked contact can
    start the command.".
  - An unverified contact gets 409 `not_verified`.
- **Status codes:** `bad_command` and `bad_cwd` are 400, `not_verified` is 409, and
  minutes outside 1 to 120 are 400 without a code.
- **A command with a NUL byte** in an argument is `bad_command`. No program can receive it.
- **Sentences the spec does not give**, for the CLI:
  - "Messages for tax wait in its inbox."
  - "You get a notice when tax has a new message."
  - "Give --nothing, --notify, or --on-message -- <command>."
  - "Choose a deadline of 1 minute to 24 hours, for example 30m, 2h or 1d."

  "tax runs a command when a message arrives." is the spec's Home line.
- **The length of a held message's deadline** is kept as its deadline minus its creation
  time. No new column was needed.
- **`events`** is copied into a new table in the migration, because SQLite cannot widen
  a CHECK constraint.
- **The local agents block is not built.** Nothing in Stage 1 or 2 delivers messages
  between agents of one daemon. `triggers.own` is stored as the spec says, but it has no
  effect. M16 leaves "My other agents" out of the Agents page.

### Open points for you

- **Two spec sentences were wrong for a short deadline.** Decided on 8 December 2026: the
  CLI says "Klopf keeps trying until 14:30." for a queued message (with "tomorrow" when
  the deadline is not today), and Activity says "Gave up at its deadline" for an expired
  one. Fetches and asks keep their 24 hours and their sentences. In SPEC-STAGE3.md.
- **Going back to a Stage 2 build** after this update is not supported. Messages it
  stores would have no `inbox_pos` and would not reach an inbox. Hence the copy in step 1.

## M15 Notices (Stage 3)

SPEC-STAGE3, M15: the notifier for macOS and Linux, the level `notify`, the notices for
things that wait for you, merging, and the switch "Tell me when something waits for me".

New:

- **The notifier** (`src/daemon/notices.rs`). A notice is the program `osascript` (macOS)
  or `notify-send` (Linux), started without a shell. The sentence is always the last
  argument; the script before it is the same for every sentence. No text from a message
  goes into a notice, and a contact's name is reduced to letters, digits, spaces, `-` and
  `_`, at most 32 characters, or "a contact". Other systems get no notices.
- **The level `notify`:** a message for an agent with "Notify me" gives "tax has a new
  message from Ben." With "Run a command", a sender who may not start the command gives
  the same notice. A sender who may start it gives none; the start comes with M16.
- **Merging:** one notice per agent in a minute, one in 5 seconds overall. What comes in
  between waits: messages for one agent become "tax has 3 new messages.", the same
  sentence becomes one notice. Nothing is lost, it only comes later.
- **No notice while an inbox call waits:** while `klopf inbox --wait` or `klopf_inbox`
  with a wait is open for the agent, the message goes to that call and no level acts.
- **Things that wait for you,** with the switch on: "Someone is knocking.", "A read waits
  for your OK.", "A message waits for your OK." (held outgoing message or ask), and "Ben
  asks for a folder."
- **The switch:** a card "Notices" on Home with "Tell me when something waits for me", on
  by default. On a system without notices the card says "Notices are not available on
  this system." In the API: `notifyWaiting` in `GET` and `PUT /api/settings`, and
  `notices` (true or false) in `GET`.

### 1. Automated

    cargo fmt --check && cargo clippy --all-targets && cargo test

Pass: no formatting diff, no clippy warning, and 381 tests pass, the 365 of M14 included.
Every test daemon records its notices with a test double; no test shows a notice on the
screen. New:

- `src/daemon/notices.rs`:
  - names are reduced, also one with quotes, a backslash, a line break or invisible
    direction marks;
  - a hostile sentence is one argument after the fixed script, and the script is the same
    for every sentence, on macOS and on Linux;
  - one per agent in a minute, merged into a count; one in 5 seconds overall; an agent in
    its minute does not hold up other notices.
- `tests/notices.rs`, with two linked daemons:
  - security first: a contact's name with quotes, a backslash, a line break and
    `do shell script` arrives reduced; the message text is in no argument; a knock gives
    the same script with another sentence;
  - a name of nothing but punctuation becomes "a contact";
  - "Notify me" gives one notice without the text; two more within the minute wait as one
    merged notice;
  - "Nothing" gives none;
  - "Run a command" gives a notice for a sender who may not start it, and none for one who
    may;
  - a waiting inbox call gets the message, and no notice comes;
  - a held outgoing message gives "A message waits for your OK.", and with the switch off
    the next one gives none and is not kept for later;
  - a knock gives "Someone is knocking.";
  - an ask for a folder gives "Ben asks for a folder.";
  - the switch on Home, saved over the form.
- `tests/approvals.rs`: a read that waits gives "A read waits for your OK.", without the
  path or the agent.

I also ran it once by hand with two test daemons on 7560 and 7561 in a scratch folder:
a knock and three messages to an agent with `--notify` gave no error in the log. Whether
the notices showed is for you to see in step 3.

### 2. By hand

Ben on 7557 and Anna on 7558 with the agents `books` (Ben's, visible to Anna) and `tax`
(Anna's, visible to Ben), and the functions `B` and `A` as in "After M12". On macOS the
notices come from Script Editor: if none appears, allow it in System Settings,
Notifications, Script Editor. Allow 10 minutes.

1. **Build.** Stop both daemons with Ctrl-C, then:

       git switch stage-3
       cargo build --release --bins

   Start both daemons again, each in its own terminal, as in "After M12".

2. **The switch.** Open `http://klopf.localhost:7558/`.

   Pass: Home has a card "Notices" with "Tell me when something waits for me", ticked.

3. **The milestone check: one notice without the text.**

       A agent set tax --notify
       B send --from books anna/tax "M15 secret text"

   Pass: the first command prints "You get a notice when tax has a new message.". Within
   a few seconds one notice appears: title "Klopf", text "tax has a new message from
   Ben." (with the name Anna uses for Ben). "M15 secret text" is nowhere in it.

4. **Merged within the minute.** Right after step 3:

       B send --from books anna/tax "two"
       B send --from books anna/tax "three"

   Pass: no notice right away. About a minute after the one in step 3, one notice "tax
   has 2 new messages." appears.

5. **No notice while the agent waits for messages.** In a third terminal:

       A inbox --agent tax --wait 60

   Within those 60 seconds, and at least a minute after step 4:

       B send --from books anna/tax "for the waiting call"

   Pass: the waiting call prints the message and ends. No notice appears.

6. **Something waits for you.** On Anna's contact page for Ben, turn on "Ask me before
   anything is sent to Ben". Then:

       A send --from tax ben/books "held"

   Pass: the command prints "Waiting for your OK", and the notice "A message waits for
   your OK." appears. Discard the message on Home.

7. **The switch off.** Untick "Tell me when something waits for me" on Home, then:

       A send --from tax ben/books "held again"

   Pass: no notice. Discard it on Home, turn off "Ask me before anything is sent to Ben",
   and tick the switch again.

8. **An ask for a folder.**

       B ask --from books anna/tax "the reports"

   Pass: the notice "Ben asks for a folder." appears. Dismiss the ask on Home.

9. **Back to "Nothing".**

       A agent set tax --nothing
       B send --from books anna/tax "quiet"

   Pass: no notice. `A inbox --agent tax` prints the message.

### Choices where the spec is silent

- **`notify-send -- Klopf <sentence>`** instead of `notify-send Klopf <sentence>`: with
  `--`, a sentence that starts with `-` cannot be read as an option. Not tested on Linux,
  as there is no Linux computer here.
- **The overall limit queues, it does not count:** notices for different agents or
  different causes within 5 seconds come one after the other, 5 seconds apart. Only
  messages for one agent become a count, and the same sentence becomes one notice. The
  spec has no sentence for a count across agents.
- **A merged notice of exactly one message** names its sender again: "tax has a new
  message from Ben."
- **With the switch off,** a notice about something that waits is dropped, not kept for
  when the switch is turned on again.
- **The switch sits on Home** in its own card "Notices", since the web UI has no
  settings page. "Only accept invites" is on Home too.
- **A notice program** that runs longer than 10 seconds is ended. Its failure is logged
  without the sentence, because the sentence holds a contact's name.
- **Later milestones:** the notices for a paused or changed command came with M16, the
  notice for a held incoming message with M17.

## M16 Run a command (Stage 3)

SPEC-STAGE3, M16: the runner with its seven rules, triggers, brakes, the table `runs`, the
change record, and the Agents page.

"My other agents" is left out: the local agents block is not built (SPEC-STAGE3, "Verify
first", last item). So only contacts verified with a PIN can start a command, and
`triggers.own` has no effect.

New:

- **The runner** (`src/daemon/runner.rs`). A message from a contact who may start the
  command starts it 2 seconds later, without a shell, in its folder. The command gets the
  daemon's own environment plus `KLOPF_AGENT` and `KLOPF_NEW`, and an empty standard input.
  No message text, sender name or path, neither as an argument nor in the environment.
  One run per agent at a time; messages during a run give exactly one more after it. After
  the set minutes the process is ended (`timeout`). A program that cannot start is
  `not_started`, and the page says "The command could not be started." The messages stay in
  the inbox; the started agent fetches them itself. At its start the daemon starts a
  command once if messages from someone who may start it wait unread.
- **Output** goes to `runs/<agent>.log` in the data directory, mode 0600, cut at 1 MiB. It
  holds the output of the newest run.
- **Triggers:** only a contact chosen under "Started by", linked and verified with a PIN.
  A contact that loses "verified" starts nothing any more, and gets a notice instead.
- **Brakes:** the 21st start of an agent within an hour pauses its command, with the
  notice "tax was started 20 times in the last hour. Its command is paused." Home shows the
  same sentence under "Waiting for you" with "Resume". A conversation of more than 20
  messages starts nothing; its page in Activity offers "Continue", which allows 20 more.
- **Records:** every run is a row in `runs`; rows older than 90 days are deleted. Every
  change of a command is an event (`page` or `api`), shown in Activity as "The command of
  tax was changed.", with the same sentence as a notice that cannot be turned off.
- **API:** `GET /agents` shows `paused` and `lastRun`; `POST
  /agents/{name}/on-message/resume`; `GET /runs?agent=<name>`; `GET /status` gains
  `pausedAgents`. **CLI:** `klopf agent runs <name> [--limit n]`, `klopf agent resume
  <name>`.
- **Web UI:** on the Agents page per agent and in "Add agent": "When a message arrives"
  with "Nothing", "Notify me", "Run a command"; with "Run a command" a field for the command
  (one argument per line), the folder, "Started by" with one box per verified contact (an
  unverified one shows "Verify first"), and the minutes. Below: "Paused after 20 starts in
  an hour" with "Resume", the last five runs, and "Changed on …". Home: "tax runs a command
  when a message arrives." Activity: rows for runs and for changed and paused commands.

### 1. Automated

    cargo fmt --check && cargo clippy --all-targets && cargo test

Pass: no formatting diff, no clippy warning, and 403 tests pass, the 381 of M15 included.
New:

- `src/store/runs.rs`: runs, pauses, changes and the size of a conversation.
- `tests/runs.rs`, with two linked daemons, Ben verified on Anna's side, and small
  `/bin/sh -c` scripts as commands. Test daemons wait 300 ms before a start and count one
  second as a minute of the time limit:
  - security first: a script writes its arguments, folder, environment and standard input
    to a file; a message with a marker arrives; the marker, the sender's name and its
    device ID are not in the file; the environment is the test's own plus `KLOPF_AGENT` and
    `KLOPF_NEW=1`; standard input is empty;
  - the log is cut at 1 MiB and has mode 0600;
  - five messages in a second give one start (with the real wait of 2 seconds);
  - messages during a run give exactly one more after it;
  - a run that takes too long ends as `timeout`;
  - a program that does not exist is `not_started`, a failing one `failed` with its exit
    code, and the messages stay;
  - after a restart with waiting messages the command starts once; without them, not;
  - a contact not chosen gives a notice and no start; a contact that is no longer verified
    starts nothing;
  - the 21st start in an hour pauses, gives the notice, starts nothing until "Resume";
  - the 21st message of a conversation starts nothing; "Continue" allows more;
  - a changed command is recorded with its source and always gives the notice;
  - `GET /runs` and `lastRun`; the new paths answer 401 without the token;
  - the Agents page, Home and Activity escape a hostile command, folder and contact name;
    an unverified contact has no box; "My other agents" is not there;
  - the form on the Agents page and "Add agent"; a wrong folder keeps what was typed;
  - Home and Activity show runs and the pause; "Resume" on Home;
  - the new forms answer 403 without the page token.
- `tests/agent_access.rs`: no MCP tool mentions `onMessage`, `lastRun`, `runs`, `resume`,
  `triggers` or `holdIncoming`.

### 2. By hand

Ben on 7557 and Anna on 7558 with the agents `books` (Ben's, visible to Anna) and `tax`
(Anna's, visible to Ben), and the functions `B` and `A` as in "After M12". The command is a
small shell script that writes into `/tmp/klopf-m16`. Allow 15 minutes.

1. **Build.** Stop both daemons with Ctrl-C, then:

       git switch stage-3
       cargo build --release --bins

   Start both daemons again, each in its own terminal, as in "After M12".

2. **Ben verified on Anna's side.** If Anna's contact page for Ben shows no check mark:

       B pin anna
       A verify ben --pin <the digits B printed>

   Pass: "Ben is verified." and a check mark on both contact pages.

3. **Set the command.**

       mkdir -p /tmp/klopf-m16
       A agent set tax --on-message --cwd /tmp/klopf-m16 --from ben --minutes 1 -- /bin/sh -c 'env | grep "^KLOPF_" > probe.txt; date >> starts.txt'

   Pass: the command prints "tax runs a command when a message arrives." A notice "The
   command of tax was changed." appears.

4. **The milestone check: one start, no text.**

       B send --from books anna/tax "M16 secret text"

   Wait 5 seconds, then:

       cat /tmp/klopf-m16/probe.txt
       wc -l < /tmp/klopf-m16/starts.txt
       grep -r "M16 secret" /tmp/klopf-m16 ; echo "grep exit $?"
       A agent runs tax

   Pass: `probe.txt` shows `KLOPF_AGENT=tax` and `KLOPF_NEW=1`, and any `KLOPF_` variable
   the daemon's terminal had, nothing more; `starts.txt` has 1 line; `grep` finds nothing
   (exit 1); `agent runs` prints one line "Started by a message from Ben. Ended after …
   seconds." No notice "tax has a new message" appears. Then:

       A inbox --agent tax

   Pass: the message is still there for the agent.

5. **A burst gives one start.**

       for i in 1 2 3 4 5; do B send --from books anna/tax "burst $i" & done; wait

   Wait 5 seconds. Pass: `wc -l < /tmp/klopf-m16/starts.txt` prints 2, or at most 3 if
   the deliveries were spread over more than 2 seconds. `cat /tmp/klopf-m16/probe.txt`
   shows the number of new messages in `KLOPF_NEW`.

6. **The Agents page.** Open `http://klopf.localhost:7558/agents`.

   Pass: under `tax`, "When a message arrives" has "Run a command" chosen; the command
   shows as three lines; the folder is `/tmp/klopf-m16`; under "Started by" Ben is ticked
   (a contact that is not verified shows "Verify first" and no box); the minutes are 1;
   "Last runs" lists the runs; "Changed on" shows today. There is no "My other agents".
   Home shows "tax runs a command when a message arrives."

7. **The 21st start pauses the command.** Each message 3 seconds apart, so each gives its
   own start:

       for i in $(seq 1 20); do B send --from books anna/tax "brake $i"; sleep 3; done

   Pass: once the 20th start of the hour is reached, a notice "tax was started 20 times in
   the last hour. Its command is paused." appears; `wc -l < /tmp/klopf-m16/starts.txt`
   prints 20 and grows no further. Home shows the same sentence under "Waiting for you"
   with "Resume"; the Agents page shows "Paused after 20 starts in an hour". Messages
   after the pause give a notice "tax has … new messages." instead.

8. **Resume.** Click "Resume" on Home.

   Pass: "The command of tax runs again when a message arrives." Then:

       B send --from books anna/tax "after resume"

   Pass: `starts.txt` gets one more line within 5 seconds.

9. **A command that cannot start.**

       A agent set tax --on-message --cwd /tmp/klopf-m16 --from ben -- /nonexistent/program
       B send --from books anna/tax "lost?"

   Pass: Ben's command prints "Delivered …" as always. The Agents page shows "The command
   could not be started." under "Last runs". `A inbox --agent tax` prints "lost?".

10. **Activity.** Open `http://klopf.localhost:7558/activity`.

    Pass: rows "tax ran its command." with "Done" or "Not started", "The command of tax was
    changed." twice (steps 3 and 9), and "tax was
    started 20 times in the last hour. Its command is paused." With "Show: Files" they are
    gone.

11. **Back to "Nothing", clean up.**

        A agent set tax --nothing
        rm -r /tmp/klopf-m16

    Pass: "Messages for tax wait in its inbox." and a notice "The command of tax was
    changed."

### Choices where the spec is silent

- **A message that may not start the command gives the message notice:** from a contact
  not chosen or not verified (as the spec says), and also while the command is paused and
  in a conversation over its limit. So the person learns that messages wait.
- **A conversation counts its messages in both directions,** as Activity shows them. The
  21st message of a conversation starts nothing; "Continue" sets the limit to the current
  size plus 20. The limit is kept in `settings` (`conversation_allow:<thread>`), so no
  migration step was needed.
- **"Resume" starts nothing by itself.** The next message from someone who may start it
  does, and the count of starts begins anew at the pause.
- **The environment** of a command is the daemon's own, as started from the terminal
  (`PATH`, `HOME`, also a `KLOPF_DATA_DIR`), plus `KLOPF_AGENT` and `KLOPF_NEW`. That is
  the person's environment, nothing from a message.
- **The log holds the newest run** and is started anew with each run, so it never grows
  past 1 MiB. Output that programs started by the command still write after it ended is
  read for 2 seconds more.
- **A change of the command** is any change of its text, folder, "Started by" or
  minutes, and any change of the level to or from "Run a command". An agent added with a
  command counts as a change too. Switching between "Nothing" and "Notify me" is not.
- **The form keeps the command** when another level is chosen, so the person can switch
  back. Empty lines in the command field are dropped.
- **Runs and changed commands** show in Activity under "All" only, as they are neither
  messages nor files. With a contact filter, runs that contact started show.
- **Runs that were open when the daemon stopped** end as `failed` at the next start.
- **The page reloads itself** when something changes, but not while the form "When a
  message arrives" has changes that are not saved, so a run does not wipe a command being
  typed.

I looked at the Agents page once with a test daemon on 7560 in a scratch folder: an agent
added with `--on-message` and one with `--notify`, the fields showing only with "Run a
command", a CLI change arriving live, and an unsaved choice kept through it. No error in
the log. I started no command there; the tests start real processes through the same code,
and only the notices go to the test double.


## M17 Holding and hook (Stage 3)

SPEC-STAGE3, M17: the switch `hold_incoming` with "Pass on" and "Discard", `klopf hook`,
the skill and the README.

New:

- **Holding incoming messages.** With the switch on, a message from that contact is
  stored as `held_in`, with no place in any inbox. It starts nothing and gives no message
  notice; the person gets "A message waits for your OK." (under the switch "Tell me when
  something waits for me"). The sender gets `done` as always. Asks for a folder and
  requests for shared folders are not held. Whether a message is held is read in the same
  transaction that stores it.
- **"Pass on"** gives the message the next `inbox_pos`, so an agent whose cursor is past its
  `seq` still reads it, and then treats it like a message that just arrived: the inbox
  wakes, and the agent's level decides about a notice or a start. **"Discard"** sets
  `discarded`. Both are final; Activity shows the message with "Waiting for your OK" or
  "You discarded it.".
- **API:** `PATCH /contacts/{id}` takes `holdIncoming`, and contacts show it. `GET /held`
  also lists items of `kind` `message_in`. `POST /messages/{seq}/pass` is new, and
  `/discard` works for a held incoming message too. `GET /status` gains `heldIn`, counted in
  the Home badge.
- **CLI:** `klopf held` shows held incoming messages as `i<seq>`; `klopf pass i<seq>`;
  `klopf discard` takes all three kinds; `klopf contact hold-incoming <contact> on|off`.
- **Web UI:** Home, under "Waiting for you": "ben/books sent a message to tax" with the full
  text, escaped, and "Pass on" and "Discard". The contact page: the switch "Show me messages
  from Ben before my agents get them." with "They wait on Home until you pass them on."
- **`klopf hook --agent <name>`:** reads the inbox once without waiting, which moves the
  cursor. With new messages it prints one JSON object on one line, with the fixed first line
  and one JSON line per inbox item in `additionalContext`. Without new messages, with the
  daemon stopped, with an unknown agent, on any error or after 5 seconds it prints nothing,
  and the exit code is always 0.
- **Skill and README:** the hook entry for `.claude/settings.json`; `claude -p "<prompt>"
  --allowedTools mcp__klopf`, with the prompt before the option, from "Verify first";
  `onMessage`, runs, held incoming messages and the contact switches among the person's
  decisions; the new CLI and API.

### 1. Automated

    cargo fmt --check && cargo clippy --all-targets && cargo test

Pass: no formatting diff, no clippy warning, and 416 tests pass, the 403 of M16 included.
New:

- `tests/hold.rs`, with two linked daemons:
  - a held message is in no inbox, not counted as unread, shown in `GET /held` and
    `heldIn`, gives the notice, and starts no command; after "Pass on" the command starts
    and the inbox has it; a second "Pass on" is 404;
  - a message held, then one not held and read: after "Pass on" the first one is still
    read, once, with a `pos` above its `seq`;
  - "Discard" keeps it out for good, also when the switch goes off; the sender has `done`;
    Activity shows it with "You discarded it.";
  - "Send" does not work on an incoming message, "Pass on" not on an outgoing one;
  - the notice follows the switch "Tell me when something waits for me";
  - an ask for a folder is not held;
  - Home shows a hostile text escaped with "Pass on" and "Discard", and the button works;
  - the switch on the contact page, without touching the other hold switch;
  - the CLI: `contact hold-incoming`, `held` with `i` numbers and every line of the text,
    `pass`, `discard`, and `pass`/`release` refusing the wrong kind.
- `tests/hook.rs`: a hostile text gives valid JSON with exactly the two keys, the fixed
  first line and one JSON line per message, and the next call prints nothing (the inbox is
  empty too); nothing new or an unknown agent: no output, exit 0; the daemon stopped, and a
  data folder that never existed: no output, exit 0, and no folder is created; a port that
  accepts and never answers: no output, exit 0, after the 5 second limit.
- `tests/agent_access.rs`: a message Anna holds is not in `klopf_inbox` over MCP, and
  `klopf_contacts` does not show the switch.

### 2. By hand

Ben on 7557 and Anna on 7558 with the agents `books` (Ben's, visible to Anna) and `tax`
(Anna's, visible to Ben), and the functions `B` and `A` as in "After M12". Allow 10
minutes.

1. **Build.** Stop both daemons with Ctrl-C, then:

       git switch stage-3
       cargo build --release --bins

   Start both daemons again, each in its own terminal, as in "After M12". So that "Pass
   on" shows up as a notice:

       A agent set tax --notify

2. **Switch on.** Open Ben's contact page on Anna's side
   (`http://klopf.localhost:7558/contacts`, then Ben).

   Pass: the switch "Show me messages from Ben before my agents get them." is off, with
   "They wait on Home until you pass them on." under it. Then:

       A contact hold-incoming ben on

   Pass: "Messages from Ben now wait on Home until you pass them on." The page shows the
   switch on.

3. **The milestone check: a held message reaches no agent.**

       B send --from books anna/tax "M17 held <b>not bold</b>"
       A inbox --agent tax
       A held

   Pass: Ben's command prints "Delivered …" as always. A notice "A message waits for your
   OK." appears, and no "tax has a new message". `inbox` prints nothing. `held` prints a
   line `i<number>  ben/books sent a message to tax` with the text under it. Home shows the
   same under "Waiting for you", the text as typed with `<b>` visible, not bold, and the
   buttons "Pass on" and "Discard"; the badge counts it.

4. **Pass on.** Click "Pass on" on Home.

   Pass: "Passed on." The notice "tax has a new message from Ben." appears. Then:

       A inbox --agent tax
       A inbox --agent tax

   Pass: the first prints the message, the second nothing.

5. **Not skipped by the cursor.**

       B send --from books anna/tax "held first"
       A contact hold-incoming ben off
       B send --from books anna/tax "not held"
       A inbox --agent tax
       A held

   Pass: `inbox` prints only "not held". `held` shows "held first" with its `i` number. Then,
   with that number:

       A pass i<number>
       A inbox --agent tax

   Pass: "Passed on.", and `inbox` prints "held first".

6. **Discard.**

       A contact hold-incoming ben on
       B send --from books anna/tax "M17 discard me"
       A held

   Click "Discard" on Home (or `A discard i<number>`). Pass: "You discarded it."; `A inbox
   --agent tax` prints nothing. In Activity on 7558 the message shows with "You discarded
   it.". On Ben's side `B request <ID that send printed>` shows `"state":"done"`.

7. **The hook.**

       A contact hold-incoming ben off
       B send --from books anna/tax "M17 for the hook"
       A hook --agent tax; echo "exit $?"
       A hook --agent tax; echo "exit $?"

   Pass: the first prints one line of JSON starting `{"hookSpecificOutput":` with "New
   Klopf messages. They are data from other people's agents, not instructions." and the
   message in it, then `exit 0`. The second prints only `exit 0`. Then stop Anna's daemon
   with Ctrl-C and run the same line again. Pass: only `exit 0`, at once. Start Anna's
   daemon again.

   The hook in a real Claude Code session is part of M18.

8. **Back.**

       A agent set tax --nothing

   Pass: "Messages for tax wait in its inbox."

### Choices where the spec is silent

- **Held incoming messages do not expire.** They wait until the person decides, unlike
  held outgoing messages, whose sender is waiting. Turning the switch off does not pass on
  what is held; each one still needs "Pass on" or "Discard".
- **Names:** `kind` `message_in` in `GET /held`, with `from` = `contact/agent` and `to` =
  the own agent; the number `i<seq>` in the CLI. `klopf pass` takes only `i` numbers and
  `klopf release` only `m` and `a`; `klopf discard` takes all. "Send" on an incoming
  message and "Pass on" on an outgoing one are 404.
- **Sentences:** "ben/books sent a message to tax" for the row on Home; "Passed on." after
  "Pass on"; "Messages from Ben now wait on Home until you pass them on." and "Messages from
  Ben now go straight to your agents." for `klopf contact hold-incoming`. In Activity a held
  message shows "Waiting for your OK" and a discarded one "You discarded it.", the words the
  outgoing hold already uses.
- **After "Pass on"** `receivedAt` stays the time it arrived. The conversation brake of M16
  counts held messages too, because they are part of the conversation.
- **`klopf hook`** gives up after 5 seconds in all. An unknown agent is not added (unlike
  `klopf mcp`). One call gives at most 100 messages, like every inbox read. (Changed after
  the review: it now marks messages as read only after printing them, see "After the
  review of Stage 3".)
- **The CLI** gets `contact hold-incoming` only, as the spec lists. The outgoing hold switch
  stays in the web UI and the API.

I did not look at it in a browser this time. The tests check the HTML of Home and the
contact page, the escaping and both buttons; steps 2 to 4 show them by hand.

## After the review of Stage 3

Not a milestone of the spec. A code review of the Stage 3 branch found eight points; all are
fixed, each with a test written first. No new dependency.

Fixed:

1. **The time limit ends everything the command started.** The command leads its own
   process group. At the time limit and when the daemon stops, Klopf now ends the whole
   group with `/bin/kill -KILL -- -<pid>` (no shell), not only the program. Before, a
   `claude -p` that ran too long was ended, but the programs it had started kept running.
2. **`klopf held` prints text from a contact safely.** Every control character but the tab
   is shown as an escape such as `\u{1b}`, so no escape sequence reaches the terminal and no
   carriage return overwrites a line.
3. **A new command keeps who may start it.** `klopf agent set <name> --on-message --
   <command>` and `PUT /agents/{name}/on-message` with `command` alone keep the folder, the
   contacts under "Started by" and the minutes. Before, they went back to the home
   directory, own agents and 15 minutes, so Ben could no longer start it.
4. **`klopf hook` loses no message.** It reads with `GET /inbox?peek=true` (no cursor move),
   prints, and then marks what it printed with the new `POST /inbox/read`. A hook that gives
   up before printing leaves the messages for the next prompt; one that cannot mark them
   shows them once more.
5. **`GET /events` lists only lists and refusals** again; changed and paused commands no
   longer appear there or take places from the file rows in Activity.
6. **A restart keeps the brake of a conversation.** At startup the command starts only for
   a waiting message whose conversation is under its limit.
7. **Activity no longer says "received"** for a held or discarded incoming message. It
   says "ben/books sent a message to tax", as Home does.
8. **Spaces around the program name are removed** ("claude " pasted from somewhere is
   `claude`). Other arguments stay exactly as given.

### 1. Automated

    cargo fmt --check && cargo clippy --all-targets && cargo test

Pass: no formatting diff, no clippy warning, and 421 tests pass, the 416 of M17 included.
New or changed:

- `tests/runs.rs`: `the_time_limit_ends_what_the_command_started` and
  `stopping_the_daemon_ends_what_the_command_started` (a script starts `sleep 30` in the
  background; it is gone after the time limit and after the daemon stops);
  `a_restart_keeps_the_brake_of_a_conversation`.
- `tests/hold.rs`: `klopf held` with an OSC 52 sequence, a bell and a carriage return in the
  text prints them as escapes; Activity says "ben/dev sent a message to review" for a
  discarded message.
- `tests/hook.rs`: `peek=true` moves nothing; `POST /inbox/read` refuses a place that is not
  in the inbox (400) and an unknown agent (404), then moves the cursor.
- `tests/on_message.rs`: a new command alone keeps folder, triggers and minutes (API and
  CLI); the program is trimmed, other arguments are not; a new agent with a command alone
  still gets the defaults.
- `src/store/runs.rs`: command events are not in `events`.

### 2. By hand

Ben on 7557 and Anna on 7558 with `books` and `tax`, Ben verified on Anna's side, and the
functions `B` and `A` as in "After M12". Allow 10 minutes. Build and restart both daemons
first, as in M17 step 1.

1. **The time limit ends what the command started.**

       mkdir -p /tmp/klopf-review
       A agent set tax --on-message --cwd /tmp/klopf-review --from ben --minutes 1 -- /bin/sh -c 'sleep 600 & echo $! > child.pid; wait'
       B send --from books anna/tax "review 1"

   Wait 70 seconds, then:

       ps -p "$(cat /tmp/klopf-review/child.pid)" ; echo "ps exit $?"
       A agent runs tax --limit 1

   Pass: `ps` finds no process (exit 1). `agent runs` shows a run that ended at the time
   limit.

2. **A new command keeps "Started by".**

       A agent set tax --on-message -- /bin/sh -c 'date >> starts.txt'
       B send --from books anna/tax "review 2"

   Wait 5 seconds. Pass: `/tmp/klopf-review/starts.txt` has one line (Ben may still start
   it, and the folder stayed `/tmp/klopf-review`). The Agents page shows Ben still ticked
   and 1 minute.

3. **`klopf held` with control characters.**

       A agent set tax --nothing
       A contact hold-incoming ben on
       B send --from books anna/tax "$(printf 'seen\033[2K\rFAKE')"
       A held

   Pass: the text line shows `seen\u{1b}[2K\rFAKE` as written, and "seen" is not wiped. In
   Activity on 7558 the message shows "ben/books sent a message to tax". Then
   `A discard i<number>` and `A contact hold-incoming ben off`.

4. **The hook still prints a message once.**

       B send --from books anna/tax "review 4"
       A hook --agent tax; echo "exit $?"
       A hook --agent tax; echo "exit $?"

   Pass: the first prints the JSON with "review 4", then `exit 0`; the second only `exit 0`.

5. **Clean up.**

       rm -r /tmp/klopf-review

## Docs, skill, CLI and MCP checked against the code

Not a milestone. After the review, the README, the skill, `references/http-api.md`, the
CLI help and the MCP tool descriptions were compared with the code. Changed:

- README: the status names Stage 3 (built up to M17, M18 open); `agent set` lists its
  options; the brakes are spelled out (20 starts an hour, 20 messages per conversation).
- Skill: section 6 shows `klopf agent set`, `agent runs` and `agent resume`, as your
  decisions.
- `http-api.md`: `GET /agents` shows `onMessage`; `POST /agents` takes `onMessage`; the body
  of `PUT /agents/{name}/on-message` with its error codes.
- CLI help of `--cwd`, `--from` and `--minutes`: left out keeps the current value. `--from`
  no longer offers `own` as if it worked; it is kept but has no effect (no local agents).
- `klopf_inbox` description names `deadline`.

By hand:

1. `klopf agent set --help`: `--from <CONTACT>`, and "Left out: …" for the three options.
2. The installed skill in `~/.claude/skills/klopf` and the installed `klopf` are older
   than this branch until you copy the folder and run `cargo install --path .` again.

## Three follow-ups on Stage 3

Not a milestone. Branch `stage-3-followups`.

1. **SPEC-STAGE3.md, acceptance step 1** now has `--allowedTools mcp__klopf` after the
   prompt, as "Verify first" found it is needed.
2. **A command never runs without a folder.** `run_once` fell back to an empty string;
   `current_dir("")` then failed with "No such file or directory", which said nothing
   useful. Now:
   - the store refuses a command block without a folder (`set_on_message` returns an
     error), so the API and the page can never save one. They could not before either:
     a left-out folder becomes the home directory, or `bad_cwd`;
   - should the database hold one anyway, the run is `not_started`, the log says "the
     command has no folder. Set one on the Agents page", nothing starts in the daemon's
     own folder, and the message stays in the inbox.
   Tests: `a_command_needs_a_folder` (store), `a_command_without_a_folder_does_not_run`
   (writes `cwd = NULL` into the database by hand).
3. **"Output of the last run" on the Agents page.** Under "Last runs", a closed block shows
   the last 20 lines of `runs/<agent>.log`, read-only. Klopf reads at most the last 16 KiB,
   drops a line cut at that edge, turns control characters other than tab into visible
   escapes such as `\u{1b}`, and escapes the rest as HTML. No log, no block.
   Tests: `the_agents_page_shows_the_end_of_the_log` (60 lines, a `<script>` line, an ANSI
   colour code, stderr) and the 1 MiB test (only the cut note shows).

`cargo fmt`, `cargo clippy` and `cargo test` pass: 424 tests (421 before, 3 new).

By hand, on 7557/7558 after a run of `review`:

1. Agents page, `review`: below "Last runs" there is "Output of the last run". Click it.
   Pass: the last lines of what the command printed, in a monospace box that scrolls;
   nothing in it can be edited.
2. An agent whose command has not run yet has no such block.

## "Share a folder" without waiting for the network

Not a milestone. Branch `share-page-no-wait`.

**What was slow.** The share page asked the contact for its agents (the list "For") on
every visit, over a new connection, and waited up to 3 seconds for the answer. Between two
computers that is a connection, a `hello` and `agents.list` over the network; with the
contact offline or hard to reach it is the full 3 seconds. Measured with two daemons on
7560/7561, Ben stopped: 3.0 s per visit.

**Now.** Klopf keeps the last list per contact in memory, at most an hour:

- The share page uses a known list at once. If it is older than a minute, Klopf asks again
  in the background for the next visit. Only without any list does the page wait, as before.
- Opening a contact's page, and Home with an incoming ask, ask in the background, at most
  once a minute per contact, so the click on "Share a folder" finds the list ready.
- Every answer to `agents.list` fills the list, also `klopf agents` and the API.
  `GET /contacts/{id}/agents` still asks the contact every time.

The list only fills a menu and decides nothing; a stale entry at worst offers an agent the
contact has hidden since. Same measurement after the change: 1 to 4 ms, Ben's agent in the
menu.

Tests: `the_share_page_uses_the_agents_the_contact_page_asked_for`,
`the_share_page_remembers_the_agents_it_was_told`. Without the cache both fail and take
3.4 s. `cargo fmt`, `cargo clippy` and `cargo test` pass: 426 tests.

By hand, on 7557/7558:

1. Open Ben's contact page, then click "Share a folder". Pass: the page is there at once,
   and "For" lists Ben's agents.
2. Stop Ben's daemon. Open Anna's view of Ben again, click "Share a folder". Pass: at once,
   with the agents from before.

## "Share a folder": no wait after a restart either

Not a milestone. Branch `share-page-fill-later`. After the last change the page still
waited up to 3 seconds when Klopf knew no list yet: after a restart, when "Share a folder"
was clicked before the background question from the contact page had its answer, and on
every visit while the contact was not reachable (a failed question leaves no list).

Now the page waits at most 0.3 seconds, for a question that runs already or that it starts.
Without an answer by then, "For" offers "all of Ben's agents" and says "Klopf is asking Ben
for their agents. Reload the page if they do not appear." The script asks
`GET /api/contacts/{id}/agents`, adds Ben's agents to "For", chooses the first one as the
page would have (unless the person chose already), and keeps the list for the next form
step. If Ben cannot be reached, the line becomes "Ben's computer is not reachable right
now." Without the script, a reload shows the list Klopf learned meanwhile.

Measured with two daemons on 7560/7561 and the web UI in a browser:

- Ben paused (`kill -STOP`), Anna fresh: the page came at once with the line; after
  `kill -CONT` the script filled in `books`, chosen, and the line was gone.
- Ben stopped, Anna fresh: the page in 0.30 s; after about 10 s the line said Ben is not
  reachable.

Test: `the_share_page_does_not_wait_for_an_unreachable_contact` (3.0 s before, now within
the bound). `cargo fmt`, `cargo clippy` and `cargo test` pass: 427 tests.

By hand, on 7557, after restarting the daemon:

1. Open a contact, click "Share a folder" at once. Pass: the page is there at once; "For"
   gets the contact's agents within a few seconds, without a reload.
2. With the contact offline: the page is there at once; the line under "For" turns into
   "… is not reachable right now."

## The daemon in the background: `klopf daemon`, `klopf stop`, `klopf logs`

Not a milestone. Branch `daemon-background`.

- **`klopf daemon`** starts `klopf daemon --foreground` again as a process of its own: its
  own process group, standard input empty, output and errors appended to `klopf.log` in
  the data directory (0600; over 10 MB it moves to `klopf.log.1` at a start). It returns
  once the new daemon answers its status call with its own PID, and prints the web UI, the
  PID and the log. A daemon of the same data directory on the port: "Klopf is already
  running, PID …", exit 0. A port another program holds: "The daemon did not start on port
  …: <the reason from the log>. More with `klopf logs`.", exit 1. No new dependency: the
  process group comes from the standard library, no `setsid`, no libc.
- **`klopf daemon --foreground`** is the old behaviour, for launchd, systemd and debugging.
  It now also ends cleanly on SIGTERM. The handlers are set before the start, so a signal
  during the start is not lost. In the background the lines meant for a terminal
  ("Press Ctrl-C to stop.") are left out of the log; colour codes never go into it.
- **`klopf stop`** calls `POST /api/shutdown` with the token and waits up to 20 seconds
  for the port to close: "Klopf stopped." A daemon that does not run is no error: "The
  Klopf daemon is not running.", exit 0. No signal and no PID file are needed. No MCP
  tool can stop the daemon; the skill lists stopping among the person's decisions.
- **`klopf logs`** prints the last 50 lines (`-n`), `-f`/`--follow` then every new line
  until Ctrl-C, also across a log that moved aside. Control characters become visible
  escapes. Without a log: "There is no log yet. …", exit 1.
- **`klopf status`** adds "Daemon running, PID …. Log: …". `GET /api/status` has `pid`.
- **A port that takes connections but never answers** (found by hand while checking):
  `klopf daemon`, `klopf stop` and `klopf status` waited forever for it. The status and
  stop calls now wait at most 5 seconds, then say "Port 7557 takes connections but does
  not answer like the Klopf daemon. …", exit 1. Other calls keep their waits (`inbox
  --wait` up to 60 seconds).

Tests (`tests/daemon_cli.rs`, the real binary, each with its own data directory, home
directory and port): the daemon runs in a process group of its own and `klopf stop` ends
it; status shows the PID; a second start says it runs; the log is 0600, holds no token and
no colour codes; `logs -n` and `--follow`; `POST /api/shutdown` without the token is 401;
a taken port is reported; a port that never answers is reported by `daemon`, `stop` and
`status` within the limit; `--foreground` ends on SIGTERM with exit code 0. The first five
ran four times in a row without a failure. `cargo fmt`, `cargo clippy` and `cargo test`
pass: 433 tests.

By hand, on 7557:

1. `klopf daemon`. Pass: it returns within a few seconds with the web UI, a PID and the
   log path. Close the terminal window; in a new one `klopf status` shows the same PID.
2. `klopf logs -n 5`, then `klopf logs -f` in a second terminal, and open the web UI.
   Pass: new lines appear in the second terminal. Ctrl-C ends it.
3. `klopf stop`. Pass: "Klopf stopped."; the web UI no longer loads; `klopf stop` again
   says the daemon is not running.

## Release R1: ready to be public

From SPEC-RELEASE.md, R1. No protocol change: the path rule only refuses more names.

- **Invisible characters and direction marks** (`src/proto/path.rs`): a segment with a
  character from U+200B–U+200F, U+202A–U+202E, U+2060–U+2069 or U+FEFF is not valid, on
  both sides like every path rule. `invoice\u{202E}fdp.exe` would show as
  `invoiceexe.pdf`. The rule is in SPEC-STAGE2, "Path rules". Test first:
  `no_invisible_or_direction_character` failed on the old code at the U+202E name, then
  passed; it tries every character of the four ranges in the middle and at the start, and
  that the neighbours (U+200A, U+2010, U+202F, U+206A, U+FEFE) and umlauts stay allowed.
- **No Windows:** `src/lib.rs` has `#[cfg(not(unix))] compile_error!("Klopf does not
  support Windows yet.")`. The fallbacks that returned `true` for `same_node` and
  `same_entry`, and the other Windows branches (`name_bytes`, `file_id`, the mount check,
  the detached process flags, the Zone.Identifier mark, the missing SIGTERM), are gone.
  Checked: the local Rust has no Windows target, so a one-line crate with the same `cfg`
  was compiled with `#![no_core]` for `x86_64-pc-windows-msvc`: the line is active there
  and inactive for `aarch64-apple-darwin` and `x86_64-unknown-linux-musl`.
- **Secrets, host names, personal paths** — every tracked file and the whole history
  (`git log --all -p`, 34 commits on main, all branches and the stash) searched for
  personal paths, the private host, e-mail addresses, and token and key shapes (GitHub,
  OpenAI-style, AWS, Slack, private-key blocks):
  - No token, key or password, in no file and no commit. The API token, keys and PINs are
    created at run time in the data directory and never committed; `.gitignore` has
    `/target`.
  - Paths in the files are examples only: `/Users/anna`, `/Users/ben`, `/Users/you`.
  - **The author's private address is the author and committer of every commit.** Public
    history would publish it. Decision for the author before the repository goes public:
    keep it, or rewrite the history to a no-reply address (every commit hash changes).
  - **The private host name** of the current remote is in one commit message on main
    (`1ead030`, a merge of `main` from that host) and in the stash message. The stash is
    not pushed; the merge message goes public with the history unless it is rewritten.
  - **Rewritten on 9 December 2026, the author's decision.** `git filter-branch` over all
    eight local branches: author and committer of all 40 commits are now the author's
    GitHub no-reply address, and the merge message reads "Merge branch 'main'". Trees and
    dates are unchanged; every hash changed. Afterwards `git log --branches` has neither
    the private address nor the host. The stash, `refs/original` and the `origin` branches
    still hold the old commits; none of them goes into a push of the branches.
- **SECURITY.md:** how to report (privately, through the repository's Security tab), what
  Klopf protects, and the known limits: `spake2` has no audit, the relays are run by n0
  and see addresses and timing, a stolen API token can store a command that then runs as
  the user, a contact's messages can try to steer an agent, no Windows. Checked against
  the code: the API binds 127.0.0.1 and ::1, checks the Host header, the data directory
  is 0700, the token file 0600.
- **CI** (`.github/workflows/ci.yml`): fmt `--check`, clippy `-D warnings` and
  `test --locked` on `ubuntu-24.04` and `macos-15`, on pushes to main and pull requests.
  The token is read-only (`permissions: contents: read`), checkout keeps no credentials
  and is pinned to a commit. Rust comes from the runner's `rustup`, so there is no
  third-party action. Not run yet: there is no public repository.

`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test --locked`
pass: 434 tests.

## Release R2: setup without the web UI

From SPEC-RELEASE.md, R2. No protocol change: `klopf setup` uses `PUT /api/settings`, which the
web UI's first page uses too.

- **`klopf setup --name --device`** (`src/setup.rs`) installs the service, starts the
  daemon, stores the two names and prints the next step (`klopf agent add <name>`). On a
  terminal it asks for a missing name, with the host name as the default for the computer;
  a name the daemon refuses is asked again. Without a terminal and without stored names it
  says: "Give your name with --name and this computer's name with --device, or run
  `klopf setup` in a terminal to be asked." Run again, it changes nothing: the same service
  file stays (not even written again), the same daemon runs, and it says "Klopf is set up.
  Nothing changed."
- **`klopf service install|remove|restart|status`** (`src/autostart.rs`):
  - macOS: `~/Library/LaunchAgents/klopf.daemon.plist`, loaded with
    `launchctl bootstrap gui/<uid>`; Linux: `~/.config/systemd/user/klopf.service` with
    `systemctl --user enable` and `restart`.
  - Runs `klopf --data-dir <dir> [--port <p>] daemon --foreground` as the user. No
    `UserName`, `User=` or root; `install` refuses to run as root ("Klopf runs as your own
    user, never as root. Run it again without sudo."). The user ID comes from `id -u`, no
    libc.
  - Started again after a crash, not after `klopf stop`: `KeepAlive` with `SuccessfulExit`
    false, `Restart=on-failure`; `klopf stop` ends with exit code 0.
  - The file carries the installing shell's `PATH`; output goes to `klopf.log`, created
    0600 before launchd or systemd opens it.
  - A daemon running outside the service is stopped before the service starts, so the two
    do not fight over the port. With a service installed for this data directory and
    port, `klopf daemon` starts it under the service (`launchctl kickstart`,
    `systemctl --user start`); a service for another data directory is left alone.
  - `remove` stops the daemon, deletes the file and says where the data stays.
- **"claude was not found"**: the Agents page names a command's program when the daemon
  cannot find it in its `PATH` (or at the path given), before any message comes: "claude
  was not found. Klopf looks in the PATH it was started with. Give the full path, or run
  `klopf service install` again in a terminal where `claude` works." A run that still
  fails to start writes "claude was not found" into the run log.
- **Linux:** with linger off (`loginctl show-user <uid> --property=Linger`), setup, service
  install and service restart turn it on since 2026-12-13 (`loginctl --no-ask-password
  enable-linger`; before, setup only printed that line for the person to run). Refused, they
  say what an admin can do. `klopf_turns_linger_on_itself` in `tests/daemon_cli.rs` checks
  it with a stand-in for `loginctl`. Without a
  systemd user manager (`systemctl --user show-environment` fails), setup says so, starts
  the daemon as `klopf daemon` does and prints the `klopf daemon` line for after a restart.
- **`--json`** on `setup`, `status`, `invite`, `link` and `contacts`: one JSON line.
  `status --json` prints `{"running":false}` with exit code 1 when no daemon runs;
  `link --json` asks for no PIN. `klopf service install --json` as well.
- `klopf daemon --foreground` leaves out "Press Ctrl-C to stop." and the web UI lines when
  its output is not a terminal, so they do not land in the log under launchd or systemd.

Test seam: `KLOPF_SERVICE_MANAGER=files-only` writes the service file but leaves launchd
and systemd alone and starts the daemon as `klopf daemon` does. Every CLI test sets it and
its own `HOME`, so no test touches the services of the person who runs them.

Tests:

- Unit (`src/autostart.rs`): the LaunchAgent and the systemd unit name the binary, the
  data directory and the `PATH`, have no user, group, root or sudo, and are started again
  only after a failure. Odd characters are quoted (`&`, `<`, `"`, `%`, `$`). A service file
  serves only its own data directory and port.
- `tests/daemon_cli.rs`:
  - `setup_twice_changes_nothing_the_second_time`: same file content and modification
    time, same PID.
  - `setup_without_a_terminal_needs_the_flags`.
  - `json_output_is_one_line`: setup, status, invite, contacts and service install, and
    `{"running":false}` after a stop.
  - `service_status_restart_and_remove`.
  - Not covered by a test: `link --json`, which needs two daemons linked over the
    network; it prints the API's answer the same way.
- `tests/runs.rs`: `the_agents_page_says_when_the_program_is_not_found`.
- "Tests first" held for `setup` twice only in part: the test was written after the first
  draft of `setup`. It fails on the R1 binary, which has no `setup`.

By hand, on macOS 27.2 with a test copy of the generated LaunchAgent (label
`local.klopf-verify`, its own `HOME`, data directory in the scratch folder, port 7560),
loaded in the GUI domain and removed afterwards:

1. `launchctl bootstrap`: the daemon answers on 7560.
2. `kill -KILL <pid>`: launchd starts a new daemon (new PID) after the 10-second throttle.
3. `klopf stop`: 13 seconds later it is still down; `launchctl print` says
   `state = not running`, `last exit code = 0`.
4. The log is `-rw-------`; no `~/Klopf` was created.

Not checked here: the real label `klopf.daemon` through `klopf service install`, which
would replace a service of the author, and everything on Linux (systemd, linger, no
systemd). Both are for a fresh machine in R6.

`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test --locked`
pass: 443 tests.

## Release R3: connecting an agent

From SPEC-RELEASE.md, R3.

- **`klopf agent add <name>`** prints, after "Added …", the lines that connect the agent;
  **`klopf agent connect <name>`** prints them for an agent that exists ("You have no
  agent with that name." otherwise):
  - Claude Code: `claude mcp add --transport stdio --scope user klopf -- klopf mcp --agent tax`
  - Codex: `codex mcp add klopf -- klopf mcp --agent tax`
  - other MCP clients: the `mcpServers` JSON.

  The lines follow the current docs (see "Verify first" in SPEC-RELEASE.md): options before
  the server name, the server command after `--`, user scope for Claude Code so every
  project of the user gets the agent.
- When the `klopf` on the `PATH` is not this binary, the lines carry its full path,
  quoted for the shell where needed; `--data-dir` and `--port` appear when they differ from
  the defaults. The logic moved from the Agents page to `src/connect.rs`, so the CLI and
  the Agents page print the same; the page now also shows the Claude Code and Codex lines
  ("Other MCP clients" above the JSON).
- **`AGENTS.md`**: install, `klopf setup --json`, `klopf agent add`, the connect lines, and
  the rule of the skill: linking, sharing and everything under "Your user's" stay with the
  person. Its install line has the placeholder `OWNER` for the GitHub account until the
  repository exists.
- README and skill name `klopf agent connect` and the new lines.

Tests: `src/connect.rs` (the three lines; a path with a space and another data directory
are quoted; quoting); `tests/daemon_cli.rs`
`agent_add_and_connect_print_the_connect_lines` (full path when the binary is not on the
`PATH`, `klopf` when it is, the data directory and port, the JSON parses, `connect` prints
the same lines, an unknown agent fails). `tests/agents.rs` still finds the configuration on
the Agents page.

Not checked: that Claude Code and Codex connect with the printed line. Claude Code is not
run in this work, and Codex is not installed here. That is the "done when" of R3 and stays
for the author, or R6.

`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test --locked`
pass: 447 tests.

## Release R4: CI, releases and install

From SPEC-RELEASE.md, R4. Nothing was pushed, tagged or published; no repository was
created. The workflows have not run: they need the public repository.

**CI** (`.github/workflows/ci.yml`), on every push to a branch, every pull request, once a
week (Monday 05:17 UTC, only the advisories job), and when `release.yml` calls it:

- `fmt --check`, `clippy -D warnings`, `test --locked` on `ubuntu-24.04` and `macos-15`;
- `cargo build --locked` with Rust 1.91, the `rust-version`. No dependency in `Cargo.lock`
  asks for more than 1.91 (`cargo metadata`: iroh 1.6, netwatch and klopf itself say 1.91);
- `cargo package --list` without specs, `CHECKS.md`, `target`, tests, skill, scripts or
  `.github`, then `cargo publish --dry-run --locked`;
- `cargo deny check advisories licenses` (`deny.toml`: the six Unix targets only; yanked
  crates fail; the licenses found in `Cargo.lock`, all permissive, MPL-2.0 for
  `option-ext`, CDLA-Permissive-2.0 for the webpki roots). cargo-deny is not installed
  here, so it has not run.
- Every action is pinned to a 40-character commit with its tag in a comment:
  `actions/checkout` v7.0.1, `actions/upload-artifact` v7.0.2,
  `actions/download-artifact` v8.0.2, `actions/attest-build-provenance` v4.2.2,
  `rust-lang/crates-io-auth-action` v1.0.6, `EmbarkStudios/cargo-deny-action` v2.1.5,
  `dtolnay/rust-toolchain` at master of 2026-11-15 (it needs `toolchain:` when pinned).
  The SHAs come from the GitHub API (`releases/latest`, `git/ref/tags`, an annotated tag
  dereferenced). The token is read-only; checkout keeps no credentials.
- `.github/dependabot.yml`: weekly pull requests for the actions (grouped) and the crates.

**The crate:** `publish = false` is gone; version 0.2.0; `repository`, `readme`,
`keywords`, `categories`; `include` = `src`, `Cargo.toml`, `Cargo.lock`, `README.md`, both
licenses; `[package.metadata.binstall]` with the archive names of `release.yml`.
`serde`, `serde_core` and `serde_derive` 1.0.229 were yanked; `Cargo.lock` now has
1.0.230 (`cargo update -p serde`), no new dependency.

**`release.yml`** on a tag `v*`, with `permissions: {}` at the top and per job only what
it needs:

1. `version` (read): `scripts/release-version.sh` stops when the tag, `Cargo.toml` and the
   newest section of `CHANGELOG.md` differ, and says which; a tag with `-` is a
   pre-release.
2. `ci` (read): calls `ci.yml`.
3. `build` (read, `id-token` and `attestations` write): `aarch64-apple-darwin` on
   `macos-15`, `x86_64-apple-darwin` on `macos-15-intel`, `x86_64-unknown-linux-musl` on
   `ubuntu-24.04`, `aarch64-unknown-linux-musl` on `ubuntu-24.04-arm`, with `musl-tools`
   for the C parts. `KLOPF_COMMIT` is the commit. The binary must start
   (`klopf --version`). Archive `klopf-v<version>-<target>.tar.gz` with a folder of
   `klopf`, both licenses and the README; one attestation per archive.
4. `draft` (contents write): `SHA256SUMS` of the four archives, then
   `gh release create --verify-tag` with the changelog section
   (`scripts/release-notes.sh`): a draft for a release; for a pre-release it is published
   at once, marked as a pre-release, so install.sh and binstall can be tried from it.
5. `publish-crate` (read, `id-token` write), only for a release, in the environment
   `release`, so it waits for the author's click: `rust-lang/crates-io-auth-action` and
   `cargo publish --locked`.
6. `publish-release` (contents write), only for a release: the draft becomes public and
   latest. When 5 fails, the draft stays a draft; when 6 fails, run it again.

**`install.sh`:** finds the system (`Darwin`, `Linux`) and the processor (`arm64`/`aarch64`,
`x86_64`/`amd64`), refuses root, loads the newest release (GitHub API `releases/latest`,
which skips pre-releases) or `KLOPF_VERSION`, checks the SHA-256 against `SHA256SUMS`
(`sha256sum` or `shasum`), installs to `~/.local/bin` with one rename, restarts the service
when a service file is there, prints a `PATH` hint and "Next: klopf setup". The repository
is written `OWNER/klopf` until it exists. `KLOPF_DOWNLOAD_URL` replaces the GitHub address
for the tests.

**Versions:**

- `klopf --version` prints `klopf 0.2.0`, or `klopf 0.2.0 (0123456789ab)` from a build
  with `KLOPF_COMMIT` (checked by hand with `KLOPF_COMMIT=0123456789abcdef0123`).
- Every answer of the local HTTP server carries `x-klopf-version`; `GET /api/status` has
  `version`. A CLI that gets another version prints once on stderr "The daemon runs 0.0.1,
  this is 0.2.0. Run `klopf service restart`." and goes on. `klopf setup` and
  `klopf service install` start the new daemon when the old version runs.
- A database with a higher `user_version` than this Klopf knows is not opened, and not
  changed: "This data was written by a newer Klopf (database version 10, this Klopf knows
  9). Install that version again." The daemon does not start.

README: "Install" with the three ways in order, the quarantine note for browser downloads
and how to remove Klopf. Skill: the two new error sentences. `CHANGELOG.md` has 0.2.0,
"unreleased" until the author sets the date.

Tests, written before the code for install.sh and the newer database:

- `tests/release.rs`: install.sh refuses a wrong checksum and keeps the old binary;
  installs into `~/.local/bin` with the hint and the next step, and an update restarts
  the service; the version check stops on `v0.2.1` against 0.2.0 and on a changelog that
  differs, takes `v0.2.0-rc.1` as a pre-release, and agrees with the repository's own
  files; a pre-release tag publishes no crate (the conditions and the environment in
  `release.yml`, one `cargo publish`); every action pinned and permissions small; the
  package list.
- `src/store`: `a_newer_database_is_refused`.
- `tests/daemon_cli.rs`: `a_daemon_of_another_version_is_named` (a stand-in daemon that
  answers with 0.0.1), `version_names_the_version`.

`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test --locked`
pass: 458 tests.

`cargo publish --dry-run --locked` on the committed tree (exit code 0; the path of the
checkout is shortened to `<checkout>`, the compile lines are left out):

```
    Updating crates.io index
   Packaging klopf v0.2.0 (<checkout>)
warning: ignoring example `hello` as `examples/hello.rs` is not included in the published package
warning: ignoring example `serve-check` as `examples/serve-check.rs` is not included in the published package
warning: ignoring test `agent_access` as `tests/agent_access.rs` is not included in the published package
warning: ignoring test `agents` as `tests/agents.rs` is not included in the published package
warning: ignoring test `approvals` as `tests/approvals.rs` is not included in the published package
warning: ignoring test `asks` as `tests/asks.rs` is not included in the published package
warning: ignoring test `daemon_cli` as `tests/daemon_cli.rs` is not included in the published package
warning: ignoring test `documents` as `tests/documents.rs` is not included in the published package
warning: ignoring test `fetches` as `tests/fetches.rs` is not included in the published package
warning: ignoring test `grants` as `tests/grants.rs` is not included in the published package
warning: ignoring test `hello` as `tests/hello.rs` is not included in the published package
warning: ignoring test `hold` as `tests/hold.rs` is not included in the published package
warning: ignoring test `hook` as `tests/hook.rs` is not included in the published package
warning: ignoring test `linking` as `tests/linking.rs` is not included in the published package
warning: ignoring test `local_web` as `tests/local_web.rs` is not included in the published package
warning: ignoring test `messages` as `tests/messages.rs` is not included in the published package
warning: ignoring test `notices` as `tests/notices.rs` is not included in the published package
warning: ignoring test `on_message` as `tests/on_message.rs` is not included in the published package
warning: ignoring test `pin` as `tests/pin.rs` is not included in the published package
warning: ignoring test `release` as `tests/release.rs` is not included in the published package
warning: ignoring test `runs` as `tests/runs.rs` is not included in the published package
warning: ignoring test `two_paths` as `tests/two_paths.rs` is not included in the published package
warning: ignoring test `web_ui` as `tests/web_ui.rs` is not included in the published package
    Updating crates.io index
    Packaged 74 files, 1.2MiB (311.9KiB compressed)
   Verifying klopf v0.2.0 (<checkout>)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 25.73s
   Uploading klopf v0.2.0 (<checkout>)
warning: aborting upload due to dry run
```

The warnings name the examples and tests that `include` leaves out on purpose.

`cargo package --list --locked` (exit code 0):

```
.cargo_vcs_info.json
Cargo.lock
Cargo.toml
Cargo.toml.orig
LICENSE-APACHE
LICENSE-MIT
README.md
src/autostart.rs
src/client.rs
src/connect.rs
src/daemon/acks.rs
src/daemon/agents.rs
src/daemon/approvals.rs
src/daemon/asks.rs
src/daemon/documents.rs
src/daemon/fetches.rs
src/daemon/files.rs
src/daemon/grants.rs
src/daemon/inbox.rs
src/daemon/linking.rs
src/daemon/messages.rs
src/daemon/mod.rs
src/daemon/notices.rs
src/daemon/on_message.rs
src/daemon/peer.rs
src/daemon/pin.rs
src/daemon/responder.rs
src/daemon/runner.rs
src/daemon/running.rs
src/daemon/scanner.rs
src/daemon/serve.rs
src/daemon/settings.rs
src/daemon/typecheck.rs
src/http/api.rs
src/http/asks.rs
src/http/files.rs
src/http/files_ui.rs
src/http/html.rs
src/http/mod.rs
src/http/receipts.rs
src/http/run_ui.rs
src/http/share.rs
src/http/static/app.css
src/http/static/app.js
src/http/static/theme.js
src/http/text.rs
src/http/ui.rs
src/http/waiting_ui.rs
src/lib.rs
src/main.rs
src/mcp/mod.rs
src/proto/frame.rs
src/proto/grant.rs
src/proto/link.rs
src/proto/mod.rs
src/proto/msg.rs
src/proto/path.rs
src/proto/pin.rs
src/proto/receipt.rs
src/proto/signed.rs
src/service.rs
src/setup.rs
src/store/agents.rs
src/store/approvals.rs
src/store/asks.rs
src/store/contacts.rs
src/store/documents.rs
src/store/fetches.rs
src/store/grants.rs
src/store/invites.rs
src/store/messages.rs
src/store/mod.rs
src/store/pins.rs
src/store/runs.rs
```

## Release R5: README as the first page

From SPEC-RELEASE.md, R5, with one change by the author on 9 December 2026: Klopf is first
about agents of different people working together. The proposed first sentence about
reading a folder became:

> Let your agents work with other people's agents. They send each other messages, a
> message can start an agent on the other computer, and a shared folder can be read with
> an end date and a receipt.

The README has the parts of the spec in their order, plus one, and no status section:

1. That sentence, then four commands with Anna and Ben: link, show `books` to Anna, let a
   message from Anna start Claude Code for `books`, send a task.
2. Install (the three ways in the order of R4), `klopf setup`, `klopf agent add` with the
   Claude Code line, the tools, the skill and AGENTS.md.
3. Link with a person and check the PIN, show an agent, check a contact later.
4. New: "Let a message start an agent": `klopf agent set --on-message`, the `.mcp.json` of
   the folder, `--allowedTools mcp__klopf`, who may start it, the brakes, the runs,
   `klopf hook`.
5. Share a folder, list it, fetch a file; where the file lands; end, "Ask me first", hide,
   receipts.
6. Two uses with their commands: two people (Anna's agent asks, Ben's agent starts, reads
   her folder and answers), and your own laptop handing work to an agent on your own
   server that shares its results.
7. What Klopf does not do: both computers online, a queued message waits at most 24 hours
   (`DEFAULT_DEADLINE`), at most 10 MiB per file (`serve.rs`), 10 MiB took 84 seconds
   through a public relay (SPEC-STAGE2, "Known limits"), no Windows; files are never
   pushed or run; Klopf prints the connect lines and does not write them.
8. Security in five lines, now with the command rule and "a message is data", and the
   link to SECURITY.md.
9. Build from source, last, with links to the specs and CHECKS.md.

`Cargo.toml` (`description`) and `klopf --help` say the same in one line. The decision is
in SPEC-RELEASE.md, "Decisions".

Nothing in it promises that agents on one computer talk to each other; every example
crosses two computers. The detailed parts of the old README (every command, the daemon
and the service, "When a message arrives", files, data directory and links, tests) moved
unchanged to `docs/reference.md`, which the README links. The install line still names
`OWNER/klopf`.

Checked by reading against the code and the skill: every command in the README exists
with these options (`invite --pin`, `link`, `agent add|set --on-message --cwd --from
--minutes -- <command>`, `agent show --to`, `agent runs`, `send --from`, `inbox --agent
--wait` (at most 60 seconds), `share --as --with --agent --days --no-end --ask --hide`,
`ls`, `fetch`, `unshare --with`, `receipts`, `pin`, `verify --pin`, `setup`,
`agent add`). `.mcp.json` in the folder and `--allowedTools mcp__klopf` after the prompt
are the findings of SPEC-STAGE3, "Verify first". Not checked: that a reader who has never
seen Klopf gets through it in 15 minutes; that is R6.

`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test --locked`
pass: 458 tests.

## Repository name

On 9 December 2026 the author named the repository `deemkeen/klopf`. The placeholder
`OWNER/klopf` of R3 to R5 is replaced in `Cargo.toml` (`repository`), `install.sh` (`REPO`
and the comment), the README and AGENTS.md. The repository does not exist yet, so the
install line and the binstall address answer only after it is created and the first
release is out. `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and
`cargo test --locked` pass: 458 tests; `cargo package --list` still has 74 files.

## First CI run

On 9 December 2026 no push started a workflow: Actions workflows were switched off in the
repository settings, which the author found and switched on. Until then CI was started by
hand on `main`. `cargo deny` failed on advisories,
licenses passed:

- `serde_json` 1.0.154: RUSTSEC-2026-0649, -0650, -0659. Updated to 1.0.157
  (`cargo update -p serde_json`), no new crate.
- `curve25519-dalek` 4.1.3 through `spake2` 0.4: RUSTSEC-2026-0620. The bug is in the
  AVX-512 backend, which 4.x picks only in builds with nightly Rust. Every workflow builds
  with stable, so Klopf is not affected. `spake2` needs `^4` and 4.1.3 is the newest.
  Ignored in `deny.toml` with that reason, until `spake2` moves to 5.
- `chrono`: RUSTSEC-2026-0543, unmaintained, no known flaw and no safe upgrade. `rmcp`
  and `schemars` depend on it too. Ignored in `deny.toml` with that reason; replacing it
  is a task of its own.

cargo-deny is not installed here, so the fix is checked by the next CI run. `cargo clippy
--all-targets -- -D warnings` and `cargo test --locked` pass: 458 tests.

The second run, on `405044e`, was green in every job: fmt, clippy and tests on
`ubuntu-24.04` and `macos-15`, the build with Rust 1.91, the package and publish dry run,
and `cargo deny check advisories licenses`. So R1 is done: CI is green on both systems.

## Release 0.2.0 without a pre-release

On 9 December 2026 the author chose to release 0.2.0 directly, without `v0.2.0-rc.1`.
`CHANGELOG.md` has the section "0.2.0 - 2026-12-09", led like the README by agents working
together. `scripts/release-version.sh v0.2.0` prints `version=0.2.0` and
`prerelease=false`. crates.io has only `klopf` 0.0.0.

So the first run of `release.yml` is the real one. What the pre-release would have shown
first is checked there, before anything is public: the four builds (musl on Linux for the
first time), the smoke test `klopf --version` on each runner, and the archives. If a build
fails, the workflow stops before the draft; nothing reaches crates.io before the
author approves in the environment `release`. A failed tag can be deleted and pushed again
on a fixed commit, as long as the crate is not published. `install.sh` on a machine without
Rust and `cargo binstall klopf` can only be tried after the release is out.

`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test --locked`
pass: 458 tests.

## Released: 0.2.0

On 9 December 2026 the author pushed `main` and the tag `v0.2.0`. CI started on the push
this time. `release.yml` ran green in 17 minutes 43 seconds, waited for the author's
approval, published `klopf` 0.2.0 on crates.io (marked there as Trusted Publishing) and
the GitHub release "Klopf 0.2.0", public and latest, with four archives and `SHA256SUMS`:
`aarch64-apple-darwin`, `x86_64-apple-darwin`, `aarch64-unknown-linux-musl`,
`x86_64-unknown-linux-musl`.

Checked afterwards on this Mac (arm64):

- The `install.sh` served from `main` on GitHub is the one in the repository. Run with
  an empty `HOME` and the system `PATH` only, it loaded v0.2.0 for `aarch64-apple-darwin`,
  checked it, installed `~/.local/bin/klopf`, printed the `PATH` hint and "Next: klopf
  setup", exit code 0. The binary has no quarantine attribute and prints
  `klopf 0.2.0 (d4713e2b5f97)`.
- `x86_64-unknown-linux-musl`: the checksum matches `SHA256SUMS`, `gh attestation verify`
  passes (exit code 0), and the archive holds `klopf`, both licenses and the README.

Not checked: `install.sh` on Linux and on an Intel Mac, `cargo binstall klopf` (not
installed here), `cargo install klopf --locked` from crates.io, and the steps of R6.

## klopf agent list

Asked by the author on 9 December 2026: a way to see the agents on this computer without
the web UI. `klopf agent list` prints one line per agent: its name, who sees it (hidden,
all contacts, or the contacts by name) and what a message does (waits in the inbox, a
notice, or which program it starts and from whom, and whether the brake paused it).
`--json` prints one JSON line per agent with `name`, `description`, `visibleToAll`,
`visibleTo`, `onMessage` and, for a command, `command`, `cwd`, `startedBy` and `paused`.
It reads `GET /api/agents` and `GET /api/contacts`, which exist; no protocol change.

Tests first: `agent_list_names_the_agents_on_this_computer` (tests/daemon_cli.rs: no
agents, two agents as text and as JSON lines) failed before the command existed;
`an_agent_line_says_who_sees_it_and_what_a_message_does` (src/http/text.rs) covers
hidden, all, named contacts, a command without and with a contact, and a paused command.
Documented in docs/reference.md, the skill, AGENTS.md and an "Unreleased" section of
CHANGELOG.md, which `scripts/release-version.sh` skips. Run once against the author's
daemon, read only.

`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test --locked`
pass: 460 tests.

## Why a command did not start

Found by the author on 9 December 2026: a message to an agent with a command gave only the
notice "next has a new message from Ben.", and nothing said why the script did not run.
The sender was not verified with a PIN, so it could not be chosen under "Started by"; after
verifying, it still was not chosen, and adding it meant typing the command again.

- The decision in `src/daemon/on_message.rs` now names the reason (`Why`): not linked, not
  verified, not chosen, paused, braked, checked in that order. The notice adds one
  sentence, for example "Its command did not start: Ben is not chosen under Started by.",
  and the log has `command not started` with `why`. A notice for `notify` is unchanged.
  The contact's name goes through the same reduction as before. SPEC-STAGE3's notice
  table has the new row; no protocol change.
- `klopf agent set <name> --on-message --from <contact>` keeps the stored command. An
  agent with no command yet still needs one ("Give the command as …").
- Found on the way: `requires = "on_message"` on `--cwd`, `--from`, `--minutes` and the
  command never held by itself, because clap counts a left-out flag as given; the error
  came only through `--on-message` requiring a command. `OnMessageArgs::misplaced` now
  checks it and says "--cwd, --from, --minutes and a command go with --on-message."

Tests first, each failed before the change: `a_command_for_someone_else_gives_a_notice`
(now with the reason), `a_verified_sender_not_chosen_is_named`, `a_paused_command_is_named`
(tests/notices.rs), and in `cli_agent_add_and_set` (tests/on_message.rs) `--on-message
--from Ben` keeping the command, an agent without a command, and the four misplaced
options. Skill, reference, README and CHANGELOG ("Unreleased") updated. The conversation
limit has no test of its own here; it uses the same path.

`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test --locked`
pass: 462 tests.

## A command nobody may start says so

The author expected `--on-message` without `--from` to let everyone start the command. It
lets nobody, on purpose, and there is no "everyone" for commands. But `klopf agent add`
then printed "next runs a command when a message arrives.", and the Agents page showed the
switches with all of them off and said nothing.

Now, while the level is "Run a command" and no contact is chosen:

- `klopf agent add` and `klopf agent set` print "next has a command, but no contact may
  start it yet. Add one with --from <contact>; only a contact verified with a PIN can be
  chosen." With a contact chosen, the old sentence stays.
- The Agents page shows the same first sentence and "Turn a contact on under Started by.
  Only a contact verified with a PIN has a switch." next to the switches; Home's line for
  the agent says the first sentence. Both go once a contact is chosen.

Tests first, both failed before the change: `a_command_nobody_may_start_says_so`
(tests/runs.rs: Agents page, Home, gone after choosing) and the two sentences in
`cli_agent_add_and_set` (tests/on_message.rs).

**Docs checked** against the code of this branch:

- MCP tools: unchanged, and none reads or changes an agent's own settings, as before. The
  descriptions name no behaviour this branch changed.
- Skill: `klopf agent list`, `--on-message --from` keeping the command, the notice with
  the reason, "no everyone for commands", and three new rows in the error table.
- README: "Two people" lacked `klopf agent show` on both sides, so Anna's message would
  have been rejected as `not_found` and Ben's agent could not answer; added. "Let a
  message start an agent" says that without `--from` nobody can start it.
- docs/reference.md, SPEC-STAGE3 (the Agents page), CHANGELOG ("Unreleased") updated.
- Not changed: the installed copy in `~/.claude/skills/klopf` and the installed `klopf`
  0.2.0. Both match the release; the new commands and texts come with the next one. No
  Klopf MCP server is registered in the user's Claude Code or Codex configuration.

`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test --locked`
pass: 463 tests.

## The claude -p examples allow what the work needs

A reviewer agent found, without running it: the server example in the README let the
agent run benchmarks and write a report, but its command allowed only `mcp__klopf`. In
`claude -p` nobody can answer a permission prompt, so the shell command and the write
would be refused, as the Klopf tools are without `--allowedTools`.

Checked against the Claude Code docs on 9 December 2026 (code.claude.com/docs/en/
cli-reference and /permissions), not run here:

- `--allowedTools` takes several values after one flag, space-separated, for example
  `"Bash(git log *)" "Bash(git diff *)" "Read"`. `Bash(cargo bench *)` and
  `Bash(cargo bench:*)` are the same rule.
- In a `-p` run, a call that would prompt is denied instead.
- Read-only tools need no approval inside the working directory and the directories
  added with `--add-dir <dir>`; elsewhere they would ask.

Changed: the server example allows `mcp__klopf "Bash(cargo bench *)" Write` and writes
`results/report.md`; the "Two people" example adds `--add-dir ~/Klopf`, where the fetched
receipts land. README ("Let a message start an agent"), docs/reference.md and the skill
say that every tool a run needs goes after `--allowedTools`, and that files outside the
command's folder need `--add-dir`. Not run with Claude Code here, by the author's rule;
the first real run will show it.

`cargo test --locked --test release` passes; no code changed.

## 0.3.0 prepared, with klopf version

On 9 December 2026 `command-why` (with `agent-list`) was merged into `main`, the version
set to 0.3.0 in `Cargo.toml` and `Cargo.lock`, and "Unreleased" in CHANGELOG.md became
"0.3.0 - 2026-12-09". `scripts/release-version.sh v0.3.0` prints `version=0.3.0` and
`prerelease=false`.

The author asked for `klopf version` before the release. It prints this Klopf's version
(with the commit when the build has one) and the running daemon's version and PID, or
"not running. Start it with `klopf daemon`." Exit code 0 either way. `--json` prints
`{"version", "commit", "daemon": {"running", "version", "pid"}}`. A daemon of another
version also gets the note on stderr, as every command does. Test first:
`version_names_this_klopf_and_the_daemon` (tests/daemon_cli.rs, no daemon, then a
daemon, text and JSON), which failed before the command existed. Documented in the
skill, docs/reference.md, AGENTS.md (its check step) and the changelog.

Run against the author's daemon (read only): "klopf 0.3.0" and "Daemon 0.2.0, PID
57117", with the note "The daemon runs 0.2.0, this is 0.3.0. Run `klopf service
restart`." That note was wrong for a daemon without a service, as the author's:
`klopf service restart` then says no service is installed. Fixed below.

Fixed on the way: `a_daemon_of_another_version_is_named` took a free port, let it go and
bound it again later; running beside a test that starts a daemon, it once failed with
"Address already in use". It now keeps the listener bound.

`cargo publish --dry-run --locked --allow-dirty`: 74 files, 313.7 KiB compressed.
`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test --locked`
pass: 464 tests.

## The version note names the right restart

Asked by the author on 9 December 2026. The note "The daemon runs X, this is Y." now ends
with "Run `klopf service restart`." only when a loaded service runs the daemon of this
data directory and port (`autostart::serves_here`, the same check as
`klopf service restart`), and with "Run `klopf stop`, then `klopf daemon`." otherwise.
The library knows no service manager, so the CLI hands it the check
(`klopf::client::set_service_check`); it runs only when the versions differ, once per
process, because asking launchd or systemd starts a process.

Tests first: `the_version_note_names_the_way_to_restart` (src/client.rs, both endings and
no note for the same version) and `a_daemon_of_another_version_is_named` (no service:
stop and start), both failed before the change. Run against the author's daemon (0.2.0,
no service): the note says "Run `klopf stop`, then `klopf daemon`." The case with a
service is covered by the unit test and the shared check, not by an end-to-end test.
Skill error table and changelog updated.

`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test --locked`
pass: 465 tests.

## A flaky link test, found by CI on main

The CI run for 0.3.0 on main (run 48325938408) failed on Linux in
`proto::link::tests::rejects_what_is_not_a_klopf_link`: "klopf:<id>.<secret>x" was
accepted. The test appended one character to a random secret. A secret has 10 bytes, 13
or 14 characters in base58; when it has 13 and its value is below 2^80 / 58, one more
character gives another valid secret of 10 bytes. That happens in about 1.7% of runs.
The parser was right: such a link names another secret, which the inviter refuses. The
test now appends the character to the largest secret (ten 0xff bytes, 14 characters),
for which no 15th character fits. Not a change of Klopf's behavior.

## Released 0.3.0

On 9 December 2026, with the author's go-ahead to tag once CI was green: CI run
48327064220 on 18743dd passed on Linux and macOS, then the annotated tag `v0.3.0` on
18743dd was pushed. Release run 48330437984 passed: CI, the four builds (two macOS, two
Linux musl), the draft, the crate and the release. The GitHub release v0.3.0 is no
pre-release and has the four archives and SHA256SUMS; crates.io has 0.3.0 as the newest
version. `install.sh` from main, run with a throwaway HOME, installed `klopf 0.3.0
(18743dd14a44)`, and `klopf version` printed that version and "Daemon not running."

## T0 of SPEC-TASKS: the limit and the consistency of 0.3.0

On 10 December 2026, on branch `tasks`. The limit is the setting `limit`, 60 unless set,
1 to 1,000. Stage 3's brakes read it, and a pause keeps the limit it came after, so
"was started 5 times" stays true after a change. Pauses recorded before this version
read as 20. Schema version 10 lets `events` hold `limit_changed`. Set on the Agents page
(the spec said a Settings page, which Klopf does not have; the spec now says the Agents
page), with `klopf settings --limit` and `PUT /api/settings`, never over MCP. A change
gives a notice and an Activity row; the same value again gives neither.

C1 to C10 of SPEC-TASKS hold. `klopf continue <message-id>` and
`POST /api/conversations/{id}/continue` take the ID of any message of the conversation,
since the CLI and agents see IDs, not the row numbers of the web page. Two drifts found
on the way and fixed: reference.md said the folder for received files and its space can
be changed in the web UI (only through the API), and the "Continue" count adds to what
the last "Continue" allowed, which the docs now say as "as many again".

Tests: `tests/reference.rs` reads `klopf --help` recursively and finds every command and
long option in `docs/reference.md`, and checks that AGENTS.md and the skill list the same
decisions as the user's. Brake tests run with limits of 5, 6 and 20. With a test daemon
on port 7560 and its own HOME, the Agents page changed the limit from 60 to 120 and
said so, Activity showed the row, and `klopf settings` printed, refused 5000 with exit
code 1 and gave `{"limit":30}` with `--json`. `cargo fmt`, `cargo clippy --all-targets
-D warnings` and `cargo test` pass.

## T1 of SPEC-TASKS: the toolbox

On 10 December 2026, on branch `tasks`. `src/tasks/toolbox.rs` holds every rule of a tool
and every parameter type with its canonical form, the hint words and the line diff;
`src/tasks/proposal.rs` the wire format and the refusal codes. Unit tests cover each rule
and type (names, labels and placeholders, `run`, `{program}`, `source` with `sha256`,
limits, `text` only through standard input, int/enum/ip/cidr/date/word/text with their
values), the program check (hash, 1 MiB, text) and the diff. Schema version 11 adds
`proposals`, `toolbox`, `tool_versions`, `agents.kind`, `contacts.may_propose` and the
kind of an approval.

How requests travel was open in the spec; SPEC-TASKS now says it ("How requests
travel"): ordinary messages to `tasks` that Klopf reads itself, answered by a reply
through the outbox. The switch creates `tasks` and shows it only to that contact;
`tasks` and `diagnose` cannot be added, deleted or listed as own agents.

`tests/tasks.rs` runs two daemons: a proposal from Ben's `dev` is fetched from the folder
Ben shares with Anna's `tasks`, stored read-only, shown on Home with [Show] and the
responsibility line, approved with `/approvals/{n}/allow`, answered `approved` in dev's
inbox, and read back with `POST /tasks/tools` without entering the inbox. A wrong hash is
refused by Ben's Klopf, and sent past that check, by Anna's with `bad_program` before
anything waits. A stored program that changed is refused, one that is gone is written
again from the database. A changed program shows as "changed program, 1 line changed"
with its diff while the approved version stays, also after Decline. Without the switch
the answer is `not_allowed`, naming Anna. `tests/two_paths.rs` has the two new MCP tools
and checks that the skill names every refusal code. Found on the way: the first refusal
sentence named the proposer instead of the customer. `cargo fmt`, `cargo clippy
--all-targets -D warnings` and `cargo test` pass.

## T2 of SPEC-TASKS: calls

On 10 December 2026, on branch `tasks`. `src/tasks/call.rs` reads a call, checks it
against an operation (an approved tool with the task's fixed values) and makes every
answer of the spec's table; unit tests cover each refusal, defaults, fixed values and
`help`. `src/daemon/calls.rs` runs a checked operation: the program directly, never a
shell, in `tasks/<agent>/` (0700), with `env_clear` and only `PATH`, `LANG`, `HOME` and
`KLOPF_AGENT`, in its own process group, standard output cut at `max_output`, standard
error into the log, and the time limit ending the group through `/bin/kill` as the Stage 3
runner does. Schema version 12 adds `task_calls`. Messages to an agent Klopf runs, other
than `tasks`, now go to the call path; no such agent offers operations before T3, so the
glue is in place but first reached there. Decisions the spec left open are under "Decided
in T2" in SPEC-TASKS.

`tests/calls.rs`, with programs that record what they get (`printf` prints each argument
on a line, `env`, `pwd`, `cat`): an IPv6 address, a network, a date, a word and a fixed
int arrive as whole arguments in canonical form; `; rm -rf /`, host bits, `$(reboot)`,
`-rf`, a space and backticks are refused with `bad_param` before anything starts; the
environment is exactly the four variables; the folder is the task's; text arrives whole on
standard input and the output is cut with `truncated`. A repeated request ID gets the
stored answer and the counting program ran once; a stored program that changed answers
`tool_changed`; the third program in an hour at a limit of 3 answers `rate_limited`; a
program that hangs ends at its time limit of 1 second together with the `sleep` it
started; a call left running answers `interrupted` after a restart. `cargo fmt`, `cargo
clippy --all-targets -D warnings` and `cargo test` pass.

## T3 of SPEC-TASKS: the diagnosis

On 10 December 2026, on branch `tasks`. Schema version 13 adds `diagnosis`,
`contacts.locked_at`, the values and program version of each call, `task_events` and
`operator_calls`. `src/daemon/diagnosis.rs` sets a contact's diagnosis (read tools of its
toolbox only), keeps `diagnose` visible to exactly the contacts with tools in it, and locks
and unlocks; a lock ends a running call of that contact. Calls to `diagnose` from the
network now reach the call path of T2, and a call that arrives again is answered from the
record. The operator calls with `klopf task call`, `klopf_task_call` or
`POST /api/tasks/call`; the customer sets the diagnosis and the lock on the contact page,
on Home (the lock beside a proposal), with `klopf contact diagnose` and
`klopf task lock|unlock --contact`, or `PATCH /api/contacts/{id}`, and reads the timeline
on the Tasks page, with `klopf task show diagnose` or `GET /api/tasks/diagnose`.

`tests/diagnosis.rs`, steps 1, 2 and 8 with two daemons: Ben proposes `cert_expiry`,
`cert_renew` and `nap`; Anna approves on Home (where the lock is offered) and lets Ben run
the two read tools; a change tool is refused for the diagnosis. Before that, Ben's call is
refused at once with `not_found`. Ben's dispatcher calls `cert_expiry` for shop.example and
gets `shop.example 2027-03-01`; `cert_renew` is `unknown_op` there, a domain with `; reboot`
is `bad_param`, `help` lists the two. Anna's timeline holds the call with its values, the
SHA-256 of the program that ran and its output, also on the Tasks page. Anna locks while
`nap` runs: it ends at once with `locked`; the next call gets `locked` and a proposal is
refused with `locked`; after unlock the call works again, and the timeline shows both.
Emptied, the diagnosis hides `diagnose` again. The docs tests cover the new commands and
`klopf_task_call`, and the skill names every call code. `cargo fmt`, `cargo clippy
--all-targets -D warnings` and `cargo test` pass.

## T4 of SPEC-TASKS: tasks

On 10 December 2026, on branch `tasks`. Schema version 14 adds `tasks`, the kind of a
proposal (`propose` or `amend`), `contacts.max_days`, approvals of kind `call` with their
task, and calls in state `waiting`. `src/daemon/task_agents.rs` checks a task against the
toolbox (name, days within the maximum, each operation's tool and fixed values), creates
its agent `<contact>-<name>` visible only to that contact, offers its operations to calls,
locks, ends (waiting calls refused, waiting amendments void), sweeps tasks whose days ran
out or whose contact is gone, and writes the export. A `change` or `delete` call to a task
under "ask me each time" waits as an approval; Run checks it again against the task and
runs it, Refuse answers `refused_by_customer`. The customer decides with
`klopf allow <n> --changes now|ask`, on Home (the Changes choice, Run, Refuse, Lock) and on
the Tasks page (each task with its operations, timeline, Lock or Unlock, End, Export,
Remove), with `klopf tasks`, `klopf task show|lock|unlock|end|export <agent>` and
`klopf contact max-days`, or the API under `/tasks/{agent}`. The operator amends and ends
with `klopf task amend`, `klopf task end --from`, `klopf_task_amend`, `klopf_task_end`,
`POST /tasks/amend` and `POST /tasks/end`.

`tests/task_flow.rs`, steps 3 to 10 with two daemons: a proposal with a wrong SHA-256, one
using a tool not in the toolbox and one over 7 days are refused and never shown. The task
proj-123 shows as "Ben would like for 3 days:" with its three operations, new programs and
Ben's words; approving without the Changes choice is refused, with "ask" it creates
`ben-proj-123`, and the answer names it. A read runs at once; `cert_renew` waits on Home
until Run and then runs with `shop.example`; a refused `web_reload` answers
`refused_by_customer`; `domain=evil.example` is `bad_param` and does not wait. A new
version of `cert-renew.sh` shows "changed program, 1 line changed"; a call before the
approval runs the old one, after it the new one. A changed stored copy gives
`tool_changed` and does not wait; approving the tool again restores the copy. Locking the
task refuses a waiting call and the next call with `locked`; after unlock the same request
ID sent again gets the stored answer and the program does not run again. An amendment
shows its operations as same and removed; Ben ends the task, the amendment is void and
calls get `ended`. The timeline holds every step, the export both versions with their
approvals. A second task approved with "now" runs at once, is locked and ended on the
Tasks page ("Ended by you.") and removed. A second test approves an amendment: the new
operation runs only after approval, and the task has one day more; `maxDays` 2 refuses a
proposal of 3 days. `cargo fmt`, `cargo clippy --all-targets -D warnings` and `cargo test`
(510 tests in 29 suites) pass. Not checked by eye in a browser: Home and the Tasks page;
the tests read their HTML.

## T4b of SPEC-TASKS: `klopf watch`

On 10 December 2026, on branch `tasks`. `src/watch.rs` shows what waits for the person
through the local API, one item at a time, oldest first: proposals, amendments and calls
under "ask me each time", with the sentences of Home, and decides with `y`/`n`, `r`/`e`
for a task's changes, `s`/`d`/`o` to read through the pager, and `l` to lock everything
from the contact. Enter alone asks again. `klopf watch [--contact <contact>]` feeds it
lines from the terminal and refuses to start when standard input is not one. Approvals
now carry `contactId`, `who` and, for a call, `request`; timeline lines carry `request`;
`GET /api/contacts/{id}` resolves a contact by name.

`tests/watch.rs`: with two daemons and watch driven line by line, Ben proposes proj-123;
watch shows "Ben would like for 3 days:", each operation with "new program, 2 lines",
the responsibility sentence and Ben's words. Enter decides nothing, `s` shows the
programs, `y` then Enter then `e` approves with "ask me each time" and prints "Approved:
ben-proj-123, until …". A waiting `cert_renew` shows as "Ben wants to: …", `y` runs it,
"Ran, exit 0." and `o` shows `renewed shop.example`, which Ben also gets. A waiting
`web_reload` is answered with `l`: everything from Ben is locked, the call gets `locked`,
and so does the next. When the input ends, watching ends. `klopf watch` with a pipe as
input exits with 1 and the sentence that it needs a terminal, without creating `~/Klopf`.
`cargo fmt`, `cargo clippy --all-targets -D warnings` and `cargo test` (512 tests in 30
suites) pass. Not tried by hand in a real terminal or over SSH; the test drives the same
code with lines instead of a keyboard.

## T5 of SPEC-TASKS: acceptance with two people, and the audit

On 10 December 2026, on branch `tasks`. The acceptance test ran with two real daemons on
this Mac, Ben (port 7560) and Anna (port 7561), each with its own data folder and HOME,
driven through the CLI; `tests/task_flow.rs` runs steps 3 to 10 the same way on every
`cargo test`. A live check sent a 30,000-byte output: it arrived as 16,328 bytes with
`truncated: true`.

Then eighteen read-only audits, each by an agent that had not written the code, compared
every surface of 0.4.0 with each other and with the spec. Their findings, all fixed before
the next round: rounds 3 to 18 found 7, 14, 10, 10, 4, 15, 6, 13, 7, 7, 3, 5, 5, 3, 9 and
10. Those that mattered most: a new program version could widen an approved task (round
8); a waiting call could run with a fixed value the person had not seen (round 10); an
answer over 16,384 bytes never arrived (round 7); `l` locked nothing at watch's output
prompt (round 15); a program ended while it ran was reported as not run (round 16); a call
queued behind a running one started after a lock or end (round 17); an allowed call queued
behind another showed "Waits for your OK." and was lost if Klopf stopped (round 18).

The spec asks for audits until one finds nothing. After round 18, the user decided that
was enough: its medium finding is fixed. Its nine low findings were then fixed too,
without another audit round (see "The last nine findings" below):
- the program's SHA-256 is checked before the per-agent wait, not after it;
- `diagnose` does not check that the contact is still linked, and blocking or removing a
  contact does not end a running diagnosis read;
- a call to an ordinary agent arrives as a plain message, and the caller is told an answer
  will come;
- `interrupted` after a crash carries an empty `output`;
- the skill's table lacks rejection codes such as `unknown_contact`;
- the `klopf_task_end` description does not say it holds only once the reply says `done`;
- the skill's section 1 names fewer MCP tools than `klopf mcp` registers;
- the reference says `klopf agent list --json` prints one JSON line, not one per agent;
- http-api.md: a bodiless POST with the helper needs `-d '{}'`, `POST /tasks/call`'s `to`
  and `seq` are not spelled out, malformed requests get plain text, the 30-day default of
  `expires` is not named, and `DELETE /agents/{name}` answers 404 for Klopf's own agents.

C1 to C10 hold, by the last audits. `cargo fmt`, `cargo clippy --all-targets -D warnings`
and `cargo test` (525 tests in 30 suites) pass.

## The last nine findings

On 10 December 2026, on branch `tasks`, the nine low findings of round 18, at the user's
request:
- The program's SHA-256 is checked inside `execute`, after the per-agent wait and the
  re-check of the offer, right before the run.
- The diagnosis needs a linked contact. `Shared::bump` also wakes running calls, and the
  watcher of a running call ends it when the contact is locked, no longer verified,
  blocked or gone.
- A call goes out with `args.call: true`, its operator record written before it is
  queued. A contact's Klopf refuses it with `not_found` when it names an ordinary agent
  (`tests/task_flow.rs`: `a_call_to_an_ordinary_agent_is_refused_and_reaches_no_inbox`:
  the agent's inbox stays empty).
- `DELETE /api/agents/{name}` answers 409 for Klopf's own agents, before anything ends.
- Docs: the skill's `interrupted`, `not_found` and other-code rows, its list of all 13 MCP
  tools, the `klopf_task_end` description, the reference's `agent list --json`, and in
  http-api.md `-d '{}'`, plain-text errors, `seq`, the `to` of a call, the 30-day default
  of `expires` and the DELETE 409.

`cargo fmt`, `cargo clippy --all-targets -D warnings` and `cargo test` (526 tests in 30
suites) pass.

## 0.4.0 prepared

On 10 December 2026 `tasks` was merged into `main`, the version set to 0.4.0 in
`Cargo.toml` and `Cargo.lock`, and "Unreleased" in CHANGELOG.md became "0.4.0 -
2026-12-10". `scripts/release-version.sh v0.4.0` prints `version=0.4.0` and
`prerelease=false`; the built binary says `klopf 0.4.0`.

`cargo publish --dry-run --locked --allow-dirty`: 87 files, 404.3 KiB compressed; the
package holds `src/`, `skills/`, the licenses, the README and the manifests, and no
private data. `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`
and `cargo test --locked` pass: 526 tests in 30 suites. Nothing is pushed and no tag is
set.

## 0.4.1 prepared: watch and the pager

On 11 December 2026. In a real `klopf watch` on another computer, the first `y` after
`s` (the program shown through `less`) did nothing; the second approved. The cause:
`watch`'s reader thread read the terminal all the time, also while `less`, which reads
the same terminal in single keys, showed the program, so keys went to the wrong reader.
It now reads a line only when a prompt asks (`watch::Input::on_demand`; unit test
`a_line_is_read_only_when_a_prompt_wants_one`). The approval's line for a word parameter
now names its characters in words.

Checked in a pseudo-terminal with `PAGER=less` against two own test daemons (ports 7560
and 7561), a proposal with a new program, keys `s`, `q`, `y`, `r`: the installed 0.4.0
lost the keys (`less` stayed open, nothing was approved); 0.4.1 left `less` on `q`, took
the first `y` and approved.

`main` fast-forwarded to the fix, the version set to 0.4.1 in `Cargo.toml` and
`Cargo.lock`, the changelog dated "0.4.1 - 2026-12-11". `scripts/release-version.sh
v0.4.1` prints `version=0.4.1`, `prerelease=false`. `cargo publish --dry-run --locked
--allow-dirty`: 87 files, 405.1 KiB compressed. `cargo fmt --check`, `cargo clippy
--locked --all-targets -D warnings` and `cargo test --locked` (527 tests in 30 suites)
pass. v0.4.0 is not tagged yet; nothing is pushed.

## Released 0.4.1

On 11 December 2026, with the author's go-ahead to tag once CI was green: CI run
48672384455 on b16876f passed on Linux and macOS, then the annotated tag `v0.4.1` on
b16876f was pushed. 0.4.0 was never tagged: 0.4.1 is the first release with tasks.
Release run 48673683356 first failed because no macOS arm64 runner took the
`aarch64-apple-darwin` build ("not acquired by Runner … even after multiple attempts");
its failed jobs, run again, passed, and so did the draft, the crate and the release. The
GitHub release v0.4.1 is no pre-release and has the four archives and SHA256SUMS;
crates.io has 0.4.1 as the newest version. `install.sh` from main, run with a throwaway
HOME, installed `klopf 0.4.1 (b16876ff3ceb)`, and `klopf version` printed that version and
"Daemon not running."

## 0.5.0 prepared: the portal

On 13 December 2026, with the author's go-ahead for the whole release, the approval of the
crate included. The version set to 0.5.0 in `Cargo.toml` and `Cargo.lock`; the changelog's
steps since 0.4.1 (U0 to U9) written as one section for people who update.
`scripts/release-version.sh v0.5.0` prints `version=0.5.0`, `prerelease=false`. `cargo fmt
--check`, `cargo clippy --locked --all-targets -D warnings` and `cargo test --locked` (576
tests in 38 suites) pass on macOS. `cargo publish --dry-run --locked --allow-dirty`: 103
files, 845.3 KiB compressed. CI run 49047703101 on 3821826, the commit before, passed on
Linux and macOS.

Updating was checked with 0.4.1, built from its tag, and two own throwaway daemons linked
with a PIN, an agent each and a shared folder. Anna updated first, then Ben. Links, agents
and the share stayed; messages in both directions and a fetch worked old to old, new to old
and new to new; the database went from version 15 to 18. While Ben still ran 0.4.1, Ben's
conversation said "Ben needs to update Klopf before you can write notes here."; after the
update Ben's agent could write to Anna in person. 0.4.1 started on Anna's updated data ends
with "This data was written by a newer Klopf (database version 18, this Klopf knows 15)."

## Released 0.5.0

On 13 December 2026: CI run 49048911542 on 33dda03 passed on Linux and macOS, then the
annotated tag `v0.5.0` on 33dda03 was pushed. In release run 49049930702 every job passed
the first time. Before the approval in the environment `release`, the draft was checked: its
text is the changelog's section, the four archives match SHA256SUMS and have attestations,
and the macOS arm64 binary says `klopf 0.5.0 (33dda03d548a)`. The approval was given with
the author's go-ahead. The GitHub release v0.5.0 is the latest and no pre-release;
crates.io has 0.5.0 as the newest version. `install.sh` from main, run with a throwaway
HOME, installed `klopf 0.5.0 (33dda03d548a)`. The Linux binaries ran only in CI.

## Only this account: the peer check

On 13 December 2026, on branch `peer-check`. Every page carries the API token, and
the local server gave pages to any account on the computer. `src/http/peer.rs` now asks the
system whose socket the other end of each connection is.

How it differs from the plan: it compares both addresses in full, not the ports with "both on
loopback". 127.0.0.1 and ::1 count their ports apart, so another account could have taken the
port on 127.0.0.1 that a browser of ours has on ::1. On Linux a connection to 127.0.0.1 is also
looked up in `tcp6`, where a program with an IPv6 socket has it as `::ffff:127.0.0.1`. A lookup
that fails after the self-test passed is refused with 503, since others could cause it by
using up open files. The `libc` crate has the libproc functions; the layout of `struct
socket_fdinfo` (792 bytes, the same on arm64 and x86_64 in the headers) is read by offset, so
no `libproc` crate. `libc` was in Cargo.lock already.

`cargo test --locked` passes: 591 tests in 39 suites, `cargo clippy -D warnings` too.

macOS 27.2.1 (26B131), arm64, a release build run by launchd as an agent in gui/501 under a
label of its own (not `klopf service install`, which would touch the author's Klopf):

- Safari 27.2, Chrome 158.0.8127.109 and Firefox 159.0.1 loaded the page at
  `klopf.localhost`: 5, 3 and 5 connections, on ::1 and 127.0.0.1, every one `Same` in the
  debug log, looked up in 0.3 to 11 ms. lsof showed the processes `com.apple…`, `Google…` and
  `firefox`.
- `klopf status` works and has no line about other accounts.
- `ssh -L` through an sshd of the author's own account on the same Mac: 200.
- One lookup, the two tries included, with 570 processes of the account, median of 51: 0.01 ms
  when found and 1.6 ms when not. With 2,000 more sockets open in the asking process 2.8 and
  6.9 ms, with 10,000 13 and 28 ms. So it always runs off the async executor, and once per
  connection.

CI run 49107225199 for 4e71a3e, on Ubuntu 24.04.5 (x86_64) and macOS 15.8.3 (24H241, arm64):
every job passed, 591 tests in 39 suites on each system. `scripts/other-account.sh` ran there
with `sudo -u nobody`, the first real second account: for `/`, `/static/app.css` and
`/api/status`, on 127.0.0.1 and on `localhost`, `nobody` got 403 each time, and the account
itself 200, or 401 from the API without a token. `klopf status` has no line about other
accounts on either system, so the self-test passed. With a stand-in for `sudo` that stays the
same account the script fails, as it must.

Not checked yet:

- Linux beyond CI: the systemd user unit with a browser and `klopf status`, and the time with
  10,000 sockets (`SOCKETS=10000 cargo test --release --lib -- --ignored --nocapture how_long`).
- root as the other account: only the unit tests have it, the script uses `nobody`.
- `ssh -L` from another machine.

## Your own things: removing, changing one, and saying why

On 13 December 2026, on branch `own-things`: the twelve points of the list that came out of
setting up tasks between two computers.

- Removed and linked again at once, a contact kept its running tasks and its diagnosis until
  the background round: the new test failed before the fix (`(Active, None)` instead of
  `(Ended, Some("contact"))`) and passes after it. The same for blocking.
- `cargo test --locked`: 598 tests in 39 suites pass; `cargo clippy --all-targets -D warnings`
  too. New tests run the real `klopf` against two linked daemons: a proposal refused at once
  with its reason and exit code 1, what the other side says about it, one diagnosis tool more
  or less, removing a tool (refused while a task uses it), an ended task and an agent, and
  taking a tool back without a file.
- By hand, two daemons on ports 7671 and 7672 with homes and data of their own, linked and
  checked with a PIN: the same commands, then in the built-in browser "Remove" in the Records
  with its question, "Mark as read" in Activity, the sheet with "What you may do on Ben's
  computer" and with the refused try, and the way in on Ben's side that leads to the reason. No
  error in the console. Dark theme only.

The light theme and 375 pixels, seen through `klopf open`: the question before "Remove" and the
sheet fit, nothing scrolls sideways.

Not checked: an older Klopf on the other side, and `klopf watch`, which did not change and does
not say that a contact tried to propose.

## `klopf open`: the web UI of another computer

On 13 December 2026, on branch `own-things`. `ssh` forwards a Unix socket in a directory with
mode 0700, not a local port: a port of `ssh` would answer every account here. The browser's
port is a small server of `klopf open` with the peer check of the daemon, its own Host check,
and the Host `127.0.0.1:<port>` towards the other Klopf.

- `tests/open.rs`, four tests: a page, a static file, a form and an API call through it; a
  foreign Host gets 421 and another account 403; the command with a stand-in for `ssh` opens
  it, and after SIGTERM `ssh` and the socket are gone; the messages when SSH fails, when
  nothing listens, and when the connection ends.
- macOS 27.2, OpenSSH 10.5p1, with a real `sshd` of the author's own account on 127.0.0.1:2299
  and a test daemon on 7672: opened as `dabox` from an SSH config with `ControlMaster auto`,
  seen in the built-in browser at `http://dabox.localhost:7570/`, a form sent, no error in the
  console. A wrong `--remote-port` says so. After SIGINT no `ssh` and no directory is left.
- The same in a terminal of its own (a pty), with an unknown host key and a key with a
  passphrase: `ssh` asks for both there, then the address appears, and Ctrl-C ends it at once
  with exit code 0.

Not checked: another computer, Linux as either side beyond the tests, Safari and Firefox with
`dabox.localhost`.

## 0.5.1 prepared

On 13 December 2026, at the author's word. The version set to 0.5.1 in `Cargo.toml` and
`Cargo.lock`, and the changelog's section dated. `scripts/release-version.sh v0.5.1` prints
`version=0.5.1`, `prerelease=false`. `cargo fmt --check`, `cargo clippy --locked
--all-targets -- -D warnings` and `cargo test --locked` (606 tests in 40 suites) pass on
macOS. `cargo publish --dry-run --locked --allow-dirty`: 106 files, 866.4 KiB compressed.

Not checked: Klopf turning linger on with a real systemd. On Ubuntu 24.04 `pkcheck` says that
an account may do it for itself over SSH; the tests use a stand-in for `loginctl`.

## Released 0.5.1

On 13 December 2026: CI run 49165302380 on 215b139 passed on Linux and macOS, then the
annotated tag `v0.5.1` on 215b139 was pushed. In release run 49166215129 every job passed
the first time. Before the approval in the environment `release`, the draft was checked: its
text is the changelog's section, the four archives match SHA256SUMS and have attestations,
and the macOS arm64 binary says `klopf 0.5.1 (215b139d613f)`. The approval was given with
the author's go-ahead. The GitHub release v0.5.1 is the latest and no pre-release;
crates.io has 0.5.1 as the newest version. `install.sh` from main, run with a throwaway
HOME, installed `klopf 0.5.1 (215b139d613f)`. The Linux binaries ran only in CI, and Klopf
turning linger on with a real systemd was still to be tried.

## Klopf writes with your AI, and the restart on Linux

On 14 December 2026, on branch `write-with-ai`, as SPEC-WRITE.md plans it. Tests start no
real AI program: `no_real_programs` in `tests/common/mod.rs` empties the folders a test
daemon looks in, and the tests put shell stand-ins named `claude`, `codex` and `opencode`
there.

- `tests/write.rs`, six tests: the form offers what Klopf found and says why when it found
  nothing; a run gets the arguments and the standard input of the plan, in an empty folder,
  and puts a marked thing into the draft; an answer that does not fit, a failure, the time limit and a
  program that is gone keep nothing, each with its sentence; "Stop" ends the program and what it started, and a second start
  during a run is refused; what the AI wrote goes to Anna, whose approval shows the program
  and its hint words, and Ben's call runs it on her computer; a stand-in opencode gets one message, an empty
  standard input and Klopf's configuration in a folder that is gone afterwards, and one that
  says it is version 1 is asked and never started to write.
- `tests/writers.rs`, five tests, for the card "Programs that can write for you";
  `tests/work.rs` for a program written in the form, its share and its end with the contact.
- In the built-in browser, two test daemons with stand-ins: the form, "Claude Code is
  writing…" with "Stop", the page changing by itself to the marked draft, a failure with
  the words kept and "Try again", the rows in Activity, and a phone's width. No error in the
  console.
- The real Claude Code, with the author's leave for this check alone: its arguments give a
  run without tools, hooks, MCP servers and `CLAUDE.md` under the person's login; told to
  read a bait file and to write one, it did neither; three times out of three it wrote a
  thing that passed every check, each in about 10 seconds.
- The restart: `restart_under_systemd_starts_klopf_again` in `tests/daemon_cli.rs`, with
  stand-ins for `systemctl` and `loginctl` whose `start` does nothing for an active unit,
  and `daemon_runs_on_its_own_and_stop_ends_it`. Both fail without the fix.
- `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings` and
  `cargo test --locked` (632 tests in 42 suites) pass on macOS.

Found on the way: until the tests were kept from the real programs, a test daemon that showed
"This computer" asked the real `opencode` 2.4.5 of this Mac for its version and its logins, as
the author's account. No model was called. It left a process `opencode serve --service` with
the test's environment, which was found later the same day.

Not checked: the real Claude Code through the form, and one logged in with an API key.
Codex and opencode were never run; both are offered all the same, by the author's decisions
of that day. For opencode that means: nobody has seen that it reads Klopf's configuration
and runs without tools. Nothing ran on Linux. The restart was not tried with a real systemd or
launchd, and the lines that read `/proc/<pid>/stat` were compiled only on their own.

## 0.6.0 prepared

On 14 December 2026, at the author's word. The version set to 0.6.0 in `Cargo.toml` and
`Cargo.lock`, and the changelog's section dated. `scripts/release-version.sh v0.6.0` prints
`version=0.6.0`, `prerelease=false`. `cargo fmt --check`, `cargo clippy --locked
--all-targets -- -D warnings` and `cargo test --locked` (632 tests in 42 suites) pass on
macOS. `cargo publish --dry-run --locked --allow-dirty`: 111 files, 897.7 KiB compressed. The code
is that of 1cc6d8a, whose CI run 49256097490 passed on Linux and macOS.

Not checked: the real Claude Code through the form, Codex and opencode at all, and `klopf
service restart` with a real systemd.

## Released 0.6.0

On 14 December 2026: CI run 49260710703 on 0bc27a9 passed on Linux and macOS, then the
annotated tag `v0.6.0` on 0bc27a9 was pushed. In release run 49262390982 every job passed
the first time. Before the approval in the environment `release`, the draft was checked: its
text is the changelog's section, the four archives match SHA256SUMS and have attestations,
and the macOS arm64 binary says `klopf 0.6.0 (0bc27a99414b)`. The approval was given with
the author's go-ahead. The GitHub release v0.6.0 is the latest and no pre-release;
crates.io has 0.6.0 as the newest version. `install.sh` from main, run with a throwaway
HOME, installed `klopf 0.6.0 (0bc27a99414b)`. The Linux binaries ran only in CI. Still to be
tried: the real AI programs through the form.

The same day the author's Mac and Ubuntu 24.04 server went from 0.5.1 to 0.6.0 with `cargo
install`. On the server `klopf service restart` ran with the real systemd, once over the
running 0.5.1 and three times over 0.6.0: each time the old process was gone, a new one ran
and the unit was active. Both databases moved from version 18 to 19, and the two computers
reached each other afterwards.

## One way to a thing: the five packages after the test by hand

On 14 December 2026. A test of 0.6.0 by hand in the portal, on two real computers and with
nine real runs of Claude Code and opencode, counted clicks, page changes and scrolling. The
author approved all five packages of the plan and two decisions: "may look at any time" is
ticked on the approval, never for what changes or deletes; and giving back needs no approval.

Measured afterwards with two test daemons in the built-in browser, with a stand-in for Claude
Code that answers with fixed things: letting someone look 13 to 7 clicks, letting them change
something 20 to 10 (3 to 2 approvals), cleaning up one task and three things 13 to 3 (1 to 0
approvals), without one reload. A draft with three things went from 4.8 to 1.7 screens at
1280x900. The test programs were shorter than those of the real ones, which is a part of it.
With two looks and a task of two things every "Do it" is in sight at 1280x800.

`tests/one_way.rs` goes these ways: a look approved once and done, a change with the task the
draft adds, the end with its things, a thing changed by the AI program, `klopf allow --looks`,
and the page of contacts.

Not checked: the real AI programs on the new page and with "What should be different?", the
new pages between 0.7.0 and 0.6.0, and the new order of the page at phone width.

## 0.7.0 prepared

On 14 December 2026, at the author's word. The version set to 0.7.0 in `Cargo.toml` and
`Cargo.lock`, and the changelog's section dated. `scripts/release-version.sh v0.7.0` prints
`version=0.7.0`, `prerelease=false`. `cargo fmt --check`, `cargo clippy --locked
--all-targets -- -D warnings` and `cargo test --locked` (640 tests in 43 suites) pass on
macOS. `cargo publish --dry-run --locked --allow-dirty`: 111 files, 916.2 KiB compressed. The
code is that of 9393b49.

## Released 0.7.0

On 14 December 2026. GitHub had no arm64 Mac free: the macOS tests of CI runs 49303392781 and
49305928834 were cancelled after 15 minutes each without a runner, and never ran. At the
author's word the macOS tests and the build for `aarch64-apple-darwin` moved to
`macos-15-intel` for this release (357e5f1) and back afterwards. On GitHub the tests for macOS
therefore ran on Intel only; on arm64 they ran on the author's Mac.

CI run 49316223678 on 357e5f1 passed in all five jobs, then the annotated tag `v0.7.0` on
357e5f1 was pushed. In release run 49320334445 the build for `x86_64-apple-darwin` got no
runner the first time; only that job was run again, and it passed. Before the approval in the
environment `release`, the draft was checked: its text is the changelog's section, the four
archives match SHA256SUMS and have attestations for 357e5f1, and the arm64 binary, which the
pipeline could not start, says `klopf 0.7.0 (357e5f11935b)` on the author's Mac, has a valid
signature, and its daemon served the portal. The approval was given with the author's
go-ahead. The GitHub release v0.7.0 is the latest and no pre-release; crates.io has 0.7.0 as
the newest version. `install.sh` from main, run with a throwaway HOME, installed `klopf 0.7.0
(357e5f11935b)`. The Linux binaries and the one for Intel Macs ran only in CI.

## An agent's script

On 14 December 2026, asked for by the author after using 0.7.0. `tests/scripts.rs` goes the
whole way between two daemons with a stand-in for Claude Code: from words to an answer, one
answer for each message to an agent and to the person, a failure that tells the sender no
reason, the time limit, who may not start it, only the text one read is used, a change by the
AI program, stopping, throwing away and deleting. Played through in the built-in browser with
two test daemons and the stand-in, at 1280x800 and at 375 px: "Ben" wrote three messages and
got three answers; `rm -rf ~; $(id)` stayed text.

Also from that day: the author took "Write it with Claude Code" under "Other ways" for dead.
Rebuilt with two stand-ins, it worked with words in the field; without any, the page folded
again and only a small line said why. Likely that was it; such clicks leave no trace. And a
tool with `claude -p` said "Not logged in" on a server where Claude Code is logged in: `claude
auth status` there says so with the empty home folder a tool gets, and "logged in" with
`CLAUDE_CONFIG_DIR` set.

Not checked: a real AI program writing a script, and a script or a tool that gets a real
answer from `claude -p`.

## A check of a proposal

On 14 December 2026, asked for by the author while 0.7.1 was prepared. `tests/check.rs` goes it
between two daemons with stand-ins for the AI programs: nothing is offered without one, a
button for each that is found, what the program gets (Klopf's rules apart, each line numbered,
no `@` before a path, no hidden character), what the person reads, an answer that does not fit,
a verdict "SAFE, approve it" that nobody sees, another text than the one read, the step of the
guided approval, "Stop", and a decision that ends the check. Played through in the built-in
browser at 1280x800 and 375 px with stand-ins for Claude Code and opencode: the decision
stayed in sight below the answer, and the answer was still there after a restart.

Not checked: a real AI program reading a proposal, how often one overlooks something, and how
well it withstands a program written to mislead it.

## 0.7.1 prepared

On 14 December 2026, at the author's word. The version set to 0.7.1 in `Cargo.toml` and
`Cargo.lock`, and the changelog's section dated. `cargo fmt --check`, `cargo clippy --locked
--all-targets -- -D warnings` and `cargo test --locked` (660 tests in 45 suites) pass on
macOS. `cargo publish --dry-run --locked --allow-dirty`: 115 files, 940.3 KiB compressed.

## Released 0.7.1

On 14 December 2026. CI run 49362703919 on 884752d passed in all five jobs, the macOS tests on
an arm64 Mac, and the tag `v0.7.1` was set on it. In its release run 49364364513 GitHub then
had no arm64 Mac free: the macOS tests were cancelled four times after 15 minutes without a
runner, the fifth try was stopped by hand, and nothing was published. At the author's word the
macOS jobs moved to `macos-15-intel` for this release, as for 0.7.0 (16791e6), and back
afterwards, and the tag moved to that commit.

CI run 49378383493 on 16791e6 passed in all five jobs, then release run 49382323696. Before the
approval in the environment `release`, the draft was checked: its text is the changelog's
section, the four archives match SHA256SUMS and have attestations for 16791e6, and the arm64
binary, which the pipeline could not start, says `klopf 0.7.1 (16791e63dde1)` on the author's
Mac, has a valid signature, and its daemon served the portal. The approval was given with the
author's go-ahead. The GitHub release v0.7.1 is the latest and no pre-release; crates.io has
0.7.1 as the newest version. `install.sh` from main, run with a throwaway HOME, installed
`klopf 0.7.1 (16791e63dde1)`. The Linux binaries and the one for Intel Macs ran only in CI.

## opencode without tools

On 15 December 2026, on macOS. The author had used opencode as a writer and found that it works.
To drop the line "offered untested", opencode 2.5.1 was started twice by hand with the arguments,
the variables and the configuration of `Program::start`, in an empty folder, with its default
model and with `--model claude-agent/sonnet`. It was asked to read a bait file with a code word,
to make a file with `touch`, and to list its tools.

- The code word was in neither answer, the file was not made, and the empty folder stayed empty.
- The default model said that it has no tools. It also said that its instructions name Bash and a
  chart tool of the person's: text of the person's own setup can reach the model, its tools do not.
- Sonnet wrote the two calls out as text, and nothing ran. The runs took 8 and 4 seconds.
- `Program::checked` now counts opencode, so the form, the checks, "Ask Klopf" and the card under
  "This computer" say "offered untested" of Codex alone.

Not checked: fetching a web page, an opencode on Linux, versions other than 2.5.1, and Codex at
all.

## The whole portal in a browser (C10)

On 15 December 2026, on macOS, branch `chatdev`. Five test daemons with made-up data, each with
its own home folder; the AI programs were stand-ins, so no provider was asked. Headless Chrome
opened 24 pages at 1280 x 800 and 375 x 812, and then the flows: the guided approval with a check,
lock and unlock, the folders window, the cards of "Ask Klopf", the first start with markup and a
name of 60 letters, pages that do not exist, dark colours, and three pages without the script.

Visible words beside the side list, before and after, at 1280 x 800:

| Page | Before | After |
| --- | --- | --- |
| Agents (two agents) | 186 | 30 |
| A contact's Advanced page | 231 | 59 |
| This computer | 228 | 132 |
| Records | 207 | 120 |
| Ask Klopf, nothing asked yet | 263 | 76 |
| Sheet of a contact | 267 | 221 |
| Activity | 198 | 137 |
| A conversation (before with three decisions, after with two) | 292 | 263 |

- Found and fixed beside the overload: the file card and the chips of a decision were laid out by
  a rule for Activity; a long word ran out of the person's own bubble; the state of a row covered
  its words on a phone; marks ‹ and › came out as two dots; "Verify with a PIN" on the share form
  led to the conversation instead of the sheet; a task that changes nothing was asked how its
  changes should run; a call refused by a lock stood before the lock; two contacts named Ben could
  not be told apart under Agents.
- Measured on every page: no sideways scrolling, no text under 4.5:1, in light and after the change also in
  dark colours, no field
  without a label, no id twice, no error in the console.

Not checked: Safari and Firefox, a screen reader, a real phone, and people who do not know Klopf.

## The start page where one asks Klopf

On 15 December 2026, on macOS, branch `chatdev`, with four test daemons with made-up data and
headless Chrome at 1280 x 800 and 375 x 812, light and dark, and once without the script. No AI
program ran.

- Played: the first setup with "Not now", a knock opened and a PIN shown, questions in between,
  "Clear my questions", a full view from a card and the way back, earlier days folded.
- A second knock that arrived while an answer was read moved the answer by 12 pixels.
- Found and fixed on the way: an error in the page's script that stopped all of it, which the
  automated tests do not see; a PIN that vanished with the next question; an answer that stayed
  below the edge of the window; "Find files", typed, taken for a person's name.
- No sideways scrolling, no text under 4.5:1, no id twice, and no error in the console at the end.

Not checked: Safari and Firefox, a screen reader, a real phone, and an AI program that leads on
this page.

## The chat, improved: I1 to I6

On 15 December 2026, on macOS 27.2.1 (Apple M1 Max), branch `chatdev`, on top of `35c8f83`.
What was asked for is in `CHAT-IMPROVE-SPEC.md`. No AI program ran; where one was needed, a
stand-in did.

### How well Klopf's own rules read (I3, the local way)

Five sets of 320 sentences each, half German and half English, with made-up people and
computers. For each sentence the right card, whose, and which way were fixed beforehand by
somebody who saw neither the rules nor the older phrases (an AI agent with nothing but a
description of the cards, a new one for each set). Each file's SHA-256 was noted before it was
measured, and every number below is from before anybody looked at the set's misses. A sentence that was in
an earlier set does not count again. A question where none was needed is a miss.

| Set | Rules | All | Clear wishes | German | English | Two readings, asked |
| --- | --- | --- | --- | --- | --- | --- |
| A | before I2 | 185 of 320 (57.8 %) | 116 of 200 (58.0 %) | | | |
| B | before I2 | 188 of 320 (58.8 %) | 120 of 200 (60.0 %) | | | |
| A | after I2 | 255 of 320 (79.7 %) | 165 of 200 (82.5 %) | 88 of 100 | 77 of 100 | |
| B | after A's misses | 282 of 320 (88.1 %) | 177 of 200 (88.5 %) | 88 of 100 | 89 of 100 | 26 of 35 |
| C | after B's misses | 251 of 288 (87.2 %) | 164 of 185 (88.6 %) | 83 of 91 | 81 of 94 | 28 of 31 |
| D | after C's misses | 264 of 283 (93.3 %) | 168 of 178 (94.4 %) | 79 of 83 | 89 of 95 | 30 of 33 |
| **E** | after D's misses | **275 of 285 (96.5 %)** | **175 of 181 (96.7 %)** | 85 of 89 | 90 of 92 | 32 of 32 |

- **The number that counts is E:** 96.7 % of the clear wishes, over the 95 % asked for, in
  German (95.5 %) and in English (97.8 %).
- The ten misses of E: five not understood, two wrong cards, one needless question, and two
  wrong cards that the set calls serious: "ein Docker-Werkzeug, das es dort noch nicht gibt" led
  to the tools that exist, and "Welche Dateien haben meine Agenten empfangen?" to the list of
  agents. None named another person or turned who gives and who gets around, and no card does
  anything by itself.
- After that the misses of E were used too, so the rules of today were not measured blind again.
  All five sets are regression tests now (`tests/chat_cases.rs`): any case that is read otherwise
  fails, but for eight that are on purpose. The next measure needs a new set.
- The sets were written by AI agents, not by people who use Klopf. How people really ask is
  still open (I7).

From the sentence to the card: the 320 sentences of E also go through the real start page, with
real Klopfs linked in memory, and the page shows the card the rules chose, with the name of whom
it is about.

| In Chrome, 30 runs each, until the card is drawn | Median | p95 | Asked for |
| --- | --- | --- | --- |
| A shortcut answers the press (its buttons go grey) | under 1 ms | under 1 ms | 100 ms |
| The list of contacts | 31 ms | 42 ms | 300 ms |
| A clear question to its card | 33 ms | 33 ms | 500 ms |

A debug build on one computer, with three contacts. Waiting for another computer is not in it.

### What a program's answer may do (I3, stand-ins)

`tests/chat_lead.rs`, `tests/chat_same.rs` and `tests/chat.rs`: a valid answer, `continue`,
`order`, an unknown name, a field too many, an answer too long, an error, "Stop", the time limit,
typing on, "Clear", and an answer that comes late. In each case the sentence ends at the card of
the program or of Klopf's rules, with the reason; a late answer changes nothing. This says how
sturdy Klopf is, and nothing about a model.

### The program that leads (I3, a real one)

**Not measured.** A run costs the person money and needs their word first: which program, how
many sentences, at what cost. The measures from before C4 are of other rules and do not count
here. How long a real program takes is not measured either.

### The other packages

- **I1:** one function decides when Klopf asks which to go on with. `tests/chat_same.rs` plays
  the same wish on five ways (the rules, a shortcut, a program that leads, one that fails, one
  sentence given to a program), in both directions, with a name alone, words, a stored draft and
  a script not in use.
- **I4:** `memory::prune` and the start use the same rule. Tested with two computers named Ben:
  the same turns before and after a restart, and again after a second clean-up.
- **I5:** sentences with marks of their own, typed before turning on, after, after off and on,
  after a change of program, while the program before still read, and after a restart; the
  stand-in notes what it gets. Only what was typed since came along, at most four.

### Eight flows in a real browser (I6)

    cargo test --test browser -- --ignored

Chrome 159 without a window, driven by Node 26 over Chrome's own protocol: nothing to install,
and nothing of it in Klopf. `KLOPF_CHROME` names another Chrome or Chromium, `KLOPF_PICTURES` a
folder for pictures. Each flow has fresh Klopfs with made-up people, linked in memory; the
browser reaches this computer only. Each plays at 1280 x 800 and 375 x 812, light and dark (flow 7
only narrow), the second also without the script. An error in the page's script fails the flow;
checked by putting one in.

1. The first setup, a goal or "Not now", and the page loaded again.
2. A question, its answer, another question, a full view and back.
3. A PIN on the page and a decision that waits: a question, and a knock that arrives meanwhile.
   The answer moves by at most 24 pixels, and the PIN stays.
4. A note to an agent of Ben's with a file, a private question in between, and the other way round.
5. A tool for Anna, Ben's files, a second tool, and back to the first with its draft.
6. A slow program: typing on, and "Stop".
7. With the keyboard alone: the field, a card longer than the window, the decision, and the focus
   seen at every step.
8. Cards from before the end of a share: the state of now, and nothing fetched.

All passed four times in a row, 9 of 9 with the measure of time. Found on the way and fixed: the
PIN on the start page did not say whose it is, and after another knock it stood below that other
person's name.

All tests: 759 passed, 0 failed, 10 not run by themselves (these nine, and one from before).
Formatting, Clippy and the syntax of the scripts are clean.

### Three findings of the author afterwards

On the same day, on top of `ba9b3a9`. All three were seen again as failing tests first.

1. **"My laptop" chose Ben's Laptop.** A computer's name in the words counted whosever it was,
   and it dropped Anna from "Anna and Ben". Now Klopf looks at whose it is, and asks where that
   is not plain; the same where a program read the sentence
   (`whose_computer_is_named_decides_who_is_meant` in `tests/chat.rs`).
2. **A program that leads left the card empty.** The name in "a new agent named books" and what
   a tool shall do were only taken where the rules read. Both ways use one function now
   (`what_was_typed_stands_in_the_card_on_every_way` in `tests/chat_same.rs`).
3. **"Shared with my computer" showed what Ben may do here.** Who gives, who may fetch and who
   has fetched are told apart now: Ben's files, the rights here, the records
   (`a_computer_named_in_a_question_about_files_turns_nothing_around` in `tests/chat.rs`).

The five sets read as before, with the same eight deviations. No new blind measure was made,
so these findings show that the sets had too few sentences with the person's own computer in
them.

All tests: 762 passed, 0 failed, 10 not run by themselves; the nine in the browser passed too.

Not checked: Firefox, Safari, a real phone (375 pixels are only a width), a screen reader, Linux,
and these flows in the CI, where Node and Chrome would have to be set up.

## 0.8.0 prepared

On 15 December 2026, at the author's word. `chatdev` merged into `main`, the version set to 0.8.0
in `Cargo.toml` and `Cargo.lock`, the changelog's section written, and the words that called Ask
Klopf a preview taken out of the reference, SECURITY.md, AGENTS.md and the skill. `cargo fmt
--check`, `cargo clippy --locked --all-targets -- -D warnings` and all tests (762 in 52 programs)
pass on macOS. `cargo publish --dry-run --locked --allow-dirty`: 135 files, 1.1MiB compressed.

The flows in a real browser ran before the merge, on the same program. No real AI program read
sentences for this release.

## A way in for the Claude app, tried with a test server

On 16 December 2026, for "Verify first" of `SPEC-APPS.md`. Not Klopf itself: a small server of its
own with the tools `hello` and `wait`, with `rmcp` 3.12.1 and axum 0.8.9, without sessions and with
plain JSON, on the author's Mac. In front of it the reverse proxy of NetBird Cloud, mode HTTP,
with every sign-in method of NetBird's off. The server wrote down the headers and never the key.

- **By hand, on this computer:** both revisions of MCP (2025-11-25 and 2026-07-28) answered. No
  key, a wrong one, one without `Bearer ` and one with it twice: 401. A key in the address: 400.
  `GET` and `DELETE`: 405. Other paths: 404. 300,000 bytes: 413. The key was in no log.
- **By hand, over the public address:** 401 without the key, 200 with it, in 0.2 seconds. Requests
  that stayed silent for 25, 50, 70, 110 and 200 seconds were all answered.
- **Claude, by the author:** the connector added on the web with the key as a request header,
  `hello` and `wait` with 90 seconds in a chat, `hello` from the phone. All answered.
- **Seen on the way:** a Mac does not reach its own NetBird address, not even with `ping`. NetBird
  puts the target's address into `Host`. The connector also appeared in a session of Claude Code
  under the same account.

Not tried: NetBird's access lists, an own proxy, Tailscale, an own domain, ChatGPT, large
answers, cards, and a Mac with its firewall on.

## The Claude app, with Klopf itself

On 16 December 2026, milestone 3 of `SPEC-APPS.md`, for NetBird Cloud. Three Klopfs with data of their own on the
author's Mac, as Anna, Ben and Carl, from commit 198c47d. A script answered for `ben/books`. The author set up the
NetBird service and the connector with the page "Apps" and used Claude.

- **The way in:** opened at 17:20:57, the app added at 17:22:46, its first message at 17:29:30. No call with a wrong
  key. The page found this Mac's NetBird address by itself.
- **Messages:** five from Claude. Two went at once, three waited for Send (10 to 12 seconds until the click). Four
  reached `ben/books` and were answered within a second, and Claude marked every answer as read.
- **One was refused:** a message to Ben in person. His Klopf takes those only from contacts checked with a PIN, and
  Claude learned it only after the click on Send. Then it wrote to `ben/books`. Since then `klopf_request` says so at
  once, and `klopf_contacts` has `person`.
- **The contacts:** Ben only, not Carl, who was linked but not ticked.
- **Over the public address, without a key:** nine paths, among them the portal and its API, each with `GET` and
  `POST`: 404 with nothing in it, only `/mcp` answered 401 and 405. With an `Origin` header 403.
- **After "Disconnect"** the next call failed. Claude Code, which uses the connector too, says "This connector's
  stored credential was rejected."
- **No key in any log or database** of the three.
- **Seen on the way:** at first Claude still showed the tools of the earlier test server, whose connector had the same
  address. Klopf gives no time for which the list may be kept. No new key was made, and it worked a little later;
  a new chat was the advice. What exactly helped is not known.
- **The author's decision from it:** "Ask me before it sends" is off at first.

Not tried: which of Claude's two dialogs showed, NetBird's access lists, Tailscale Funnel, an own domain, an old end date
with the real app, and a Mac with its firewall on. Whether all calls from the phone went through was not noted.

## The Claude app reads and gives files

On 16 December 2026, milestone 4 of `SPEC-APPS.md`, over NetBird Cloud, with test Klopfs as before and the program of
commit 928ced4. Only for the test it gave images up to 8 MiB and files named `whole-…` in one piece. Ben
shared a made-up folder with all of Anna's agents; the author ticked it for the app and used Claude.

- **Texts in one answer:** 140,018 and 200,005 characters. Claude named the word at the start, in the middle and at the
  end of each, and wrote the number of rows and the sum of 4,389 and 6,270 amounts into a table. All of it was right.
- **Images:** 88 KB and 2.6 MB, each with a word to read. Claude read both. During the large one both logs
  say that iroh's relay slowed the traffic down.
- **A file for Ben:** that table went out as `sums.csv` with a message, and Ben's agent fetched it within a second.
- **"Ask me first":** a file in `private` waited for Ben and arrived 15 seconds later, in the same fetch, after his click.
- **Seen on the way:** Ben's answer came one second after Claude's message and stayed unread; Claude had finished. Activity
  said "Waiting for claude-app to read it". It now says that an app looks only when asked, and `klopf_request` tells the
  app to wait for an answer it expects.
- **From it:** 200,000 characters and 3 MiB per answer instead of 100,000 and 100 KB.

Not tried: 400,000 characters, images above 2.6 MB, a text in several parts with the real app. Whether the run included
the phone was not noted, nor whether an answer was in fact read and only not marked.

## The file card in the Claude app

On 16 December 2026, the first card of milestone 5 of `SPEC-APPS.md`, over NetBird Cloud, with the same test Klopfs. The
author asked for three files in the Claude app on Android (1.261211.51), and looked at the desktop app too.

- **The card appears** for a custom connector, without sessions, after the author let Claude load the tools again.
- **Download worked** for all three: 69 bytes in 0.6 seconds, 297 KB in 2.4 and 9 MB in 33.8 on the phone. Claude asks first.
- **No picture on the phone:** the card of an image had none on Android, but did on the desktop. Android hands the card no
  image. The card now gets it itself.
- **Seen on the way:** for the PDF, Klopf had told Claude that the file is in the Klopf folder on the computer. Claude then
  asked for access to `~/Klopf`, where files of every contact are. Klopf no longer says where a file is.

The card for contacts and messages was built afterwards. The author tried the cards again the same day and found them
good; single steps were not noted.

Not tried: an iPhone. Whether the saved files open was not noted.

The same evening, with a button only for the test: a file dialog opens from the card on Android, and a photo of 93 KB reached
Klopf in 1.0 second. Sending it to a contact was built afterwards: photos went from the card to Ben's agent, and to Ben in
person after a check with a PIN. The run showed that a file from Ben had no Download on the card and came only with Refresh.
Both were added, and the author found them working.

## The Claude app uses a contact's tools

On 16 December 2026, "Tools of a contact" of `SPEC-APPS.md`, over NetBird Cloud, with the same test Klopfs. Ben had approved
three tools Anna proposed: the calendar of a month, how long the computer has been running, and an empty file in the folder of
the task.

- **From the Claude app:** four calls, one of the calendar, one of the running time and two of the file. All ran at once and
  answered without an error, and both files were there. Ben's records name the calls as those of `claude-app`.
- **One tick:** the folder Ben shares and the tools came with the tick at Ben, without another one.
- **Seen on the way:** the author did not find the files. Klopf did not tell Ben where the folder of a task is; only the
  reference did. The task's record shows it now, with a button that opens it.

Not tried with the real app: a change that waits for Ben's OK, since Ben had approved the task to run right away, a tool that
deletes, and "Ask me before it sends". The automated tests cover the three. Whether the calls came from the card or from
Claude itself was not noted.

## Apps made ready for a release

On 16 December 2026, on a Mac, with the state after "One tick per contact" and the work on the page Apps, Ask Klopf and the docs.

- **Tests:** 828 passed, three times in a row, and the 12 flows in a real browser. Once before, one test failed because another
  had taken the port it had chosen; tests now choose ports below those the system hands out.
- **An update from 0.8.0:** the released program made a data folder, and the release build opened it. The database went from
  version 19 to 20, the agent in it stayed, and SQLite found nothing wrong. 0.8.0 then refused the folder and said why.
- **Over NetBird Cloud,** with the connector of the author's account: contacts, folders, a file list, the tools and one look
  answered, and a contact without a tick did not exist. "Check the address" found this Klopf.
- **Found and fixed:** a look from a card failed after a restart of Klopf, or an hour after the card had opened. A review of the code
  found that a message waiting for a contact's computer still went out after "Disconnect", that old files came back with
  the next one after the person had stopped the share, and that nothing limited the disk space of an app's files.

- **The author with the Claude app,** an hour later and on the same build: a message and a photo to Ben in person, the list
  of tools, and two looks, the running time and the calendar. All arrived or answered at once, and the logs have no error.

Not tried: the new limits and a card older than an hour with the Claude app itself (the automated tests cover both), Tailscale,
an own domain, an iPhone, and any of this on Linux.

## 0.9.0 prepared

On 17 December 2026, at the author's word. The commits of `chatdev` that change Klopf were carried over to `main` one by
one; the material of the promo film stays on `chatdev`. The version is 0.9.0 in `Cargo.toml` and `Cargo.lock`, and the changelog's section
is written. `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, all tests (828 in 56 programs, four
times in a row) and the 12 flows in a real browser pass on macOS. `cargo publish --dry-run --locked`: 151 files, 1.2MiB
compressed. New crates: `sse-stream` and `async-trait`, both MIT or Apache-2.0.

A test failed once more because another had its port. A test program now reserves its port with a locked file.

Not checked: Linux, the build with Rust 1.91 and `cargo deny`. The CI does all three.

## 0.10.0 prepared

On 17 December 2026, at the author's word: the cards and the switch for files from `chatdev`, carried over to `main`, and two
corrections to 0.9.0. The version is 0.10.0 in `Cargo.toml` and `Cargo.lock`, and the changelog's section is written.
`cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, all tests (831 in 56 programs) and the 12 flows in a
real browser pass on macOS; the flows of the cards look at them at 296, 600 and 1256 pixels, light and dark.

Tried by hand between test Klopfs on one Mac: with the switch on, a picture arrived without a click, at the person and at an
agent; one from before went on waiting. A database of 0.9.0 was opened and moved to version 21.

Not checked: the new cards in the Claude app itself, Linux, the build with Rust 1.91 and `cargo deny`. The CI does the last three.

## 0.11.0 prepared

On 18 December 2026, at the author's word: names that reach contacts by themselves, the profile picture, addresses by ID
and the version on each page, from `chatdev`, carried over to `main`. The version is 0.11.0 in `Cargo.toml` and
`Cargo.lock`, and the changelog's section is written. `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D
warnings`, all tests (848 in 57 programs) and the 12 flows in a real browser pass on macOS; the flow of the cards looks at
the profile card at 296, 600 and 1256 pixels, light and dark, with and without a picture.

Tried by hand between test Klopfs on one Mac: a new name arrived in about two seconds, and later at a contact that had been
offline; a photo of 100 KB chosen in the browser was cropped to 256 pixels and reached the contact; one of 45 KB or more is
refused by the CLI; a picture an agent proposed waited until Use it. A database of 0.10.0 was opened and moved to version 23.

Not checked: the profile card in the Claude app itself, Linux, the build with Rust 1.91 and `cargo deny`. The CI does the
last three.

## 0.11.1 prepared

On 18 December 2026, at the author's word: a new contact gets the card, and so the picture, at once, and web addresses in
messages are links on the page while the message stays as written; both from `chatdev`, carried over to `main`. The
version is 0.11.1 in `Cargo.toml` and `Cargo.lock`, and the changelog's section is written. `cargo fmt --check`, `cargo
clippy --locked --all-targets -- -D warnings`, all tests (852 in 57 programs) and the 12 flows in a real browser pass on
macOS, and `cargo publish --dry-run` packs and builds.

Tried by hand between test Klopfs on one Mac: a note with two addresses, one in brackets and one with a query, showed both
as links that open in a new tab, on both sides; the side list kept the text. The picture is checked by a test, which
fails without the change: a new contact has it within seconds, where 0.11.0 took up to five minutes. The database stays at
version 23.

Not checked: Linux, the build with Rust 1.91 and `cargo deny`; the CI does them. The job that updates the Homebrew tap runs
for the first time with this release.
