# Changelog

What changed in each version of Klopf. Versions follow [Semantic Versioning](https://semver.org);
the newest comes first. A release takes its text from its section here.

## Unreleased

The database moves to version 25; an older Klopf does not open it.

- **An answer can say that it did not work.** An agent that cannot do what a message asks answers it with
  `klopf send --reply-to <id> --failed "<why>"`, or with `failed` in `klopf_request`. The other side sees "Did not work"
  at the answer, and its agent gets `failed: true` and need not guess it from the words. The "That did not work" Klopf
  sends for a script that failed has the mark too. A contact with an older Klopf sees the text alone.
- **What became of a message.** When a message starts an agent's command on the other computer, that Klopf now says
  whether it is worked on, has ended without an answer or stopped early, never why. "books is working on it." stands
  in place of "Delivered" in the conversation and in Activity; `klopf_status`, `klopf request` and the API have it as
  `progress` beside `state`. In the Claude app the conversation and the status card say it. The switch **Tell the sender when this agent works on their message**, under Advanced in
  Agents, is on for commands you set up from now on and off for the others. While a contact's messages wait for your OK, the contact hears nothing of it.
- **A copy before the database changes.** When a new version changes `klopf.sqlite`, Klopf first copies it to
  `klopf.sqlite.v<version>.bak` beside it and keeps the two newest copies. Without a copy it changes nothing. The
  reference says how to go back.

## 0.11.1 - 2026-12-18

Two small things for the page and your contacts. After the update, run `klopf service restart` once; the database
stays at version 23, so you can go back to 0.11.0.

- **Web addresses in messages are links.** An `http://` or `https://` address in a note or a message opens in a new
  tab. Only the page shows it so; the message itself stays as written, for you, your agents and the contact.
- **A new contact sees your picture at once.** Klopf sends your card, with name and picture, as soon as you are linked;
  until now it could take up to five minutes.

## 0.11.0 - 2026-12-18

You have a profile: a picture, your name and this computer's, and your contacts see a change by
themselves.

After the update, run `klopf service restart` once. The database moves to version 23, and an older
Klopf does not open it afterwards: to be able to go back, copy the data directory first. Contacts
can stay on 0.6.0 or later; those on 0.10.0 or older get new names only when you link again, and no picture.

**Your profile**

- **A profile picture.** Under Advanced, This computer, the card **Your profile** has your picture, your name and this
  computer's. Click the picture to choose a photo: the browser crops it to a square and makes it small. Contacts see it
  instead of your initial, and you see theirs. Also `klopf settings --picture <file>`, the API (`/settings/picture`),
  and in the Claude app `klopf_profile`, a card where you tap the picture to change it. An agent of `klopf mcp` can
  only propose one with `klopf_set_picture`: Klopf asks you with the picture, **Use it** or **Decline**, and Claude
  cannot set one by itself. Klopf takes PNG, JPEG and WebP of up to 45 KB, never SVG.
- **A new name reaches your contacts by itself.** Change your name or this computer's in the same card, or with
  `klopf settings --name Dimi --device Mac`, and each linked contact gets it when their computer is online, and sends
  you theirs back. Until now they kept the old name until one of you linked again. A contact on 0.10.0 or older still
  needs that, and gets no picture.

**For agents and the Claude app**

- **Addresses that last.** `klopf_contacts` and `klopf agents` give each agent `to_id` beside `to`: the same address by
  the contact's ID, which still works after they rename themselves. Agents keep it in scripts and notes.
- When the Claude app asks for a contact by a name that is no longer theirs, Klopf tells it to look in `klopf_contacts`.

**The page**

- **The version of Klopf** stands at the foot of every page.

## 0.10.0 - 2026-12-17

Klopf can get the files a contact sends you without asking each time, and the Claude app shows a card
for everything it does with Klopf.

After the update, run `klopf service restart` once. The database moves to version 21, and an older
Klopf does not open it afterwards: to be able to go back, copy the data directory first. Contacts
can stay on 0.6.0 or later.

**Files**

- **Get files without being asked.** Under "Files from Ben" on Ben's sheet ("What Ben may do" in the conversation) is the new
  switch "Get files from Ben without asking me", in a terminal `klopf contact get-files ben on`. Klopf then
  gets the file a message brings at once, to you or to one of your agents. It is off at first, and the
  types you accept, the checks and the limit of 500 MiB stay. The files land in the folder `Klopf`, never in one you share.
- A file that waits for you has the way to the switch below it: "Always get files from Ben".

**The Claude app**

- **A card for everything.** New are the folders you may read and what is in them, where you open folders and files with a tap
  and go back up; where a message or a tool stands; and what was marked as read. To see them, let Claude
  load the tools again in the connector's settings and open a new chat.
- **The cards look like Claude:** its colours, light and dark, its typeface and its corners, with Klopf's name at
  the top. They fit every width, from a phone to a wide window, and long texts and lists begin short. For the
  typeface they load from one address, `assets.claude.ai`; before, they loaded nothing.
- `klopf_status` also returns how the message begins, and `klopf_seen` up to whose message it marked.

## 0.9.0 - 2026-12-17

The Claude app, also on your phone, can be one of your agents: it writes to your contacts, reads
what they share with you and uses the tools they allowed you.

After the update, run `klopf service restart` once. The database moves to version 20, and an older
Klopf does not open it afterwards: to be able to go back, copy the data directory first. Contacts
can stay on 0.6.0 or later.

**The Claude app**

- `klopf app` in a terminal, or the page **Apps** under Advanced, connects it: first an HTTPS address that
  leads to your computer, from Tailscale Funnel, NetBird or a proxy of your own, then the app, with a
  key that Klopf shows once. "Check the address" says what answers there. [docs/apps.md](https://github.com/deemkeen/klopf/blob/main/docs/apps.md) goes
  through it step by step. So far only the way over NetBird Cloud was tried with the real app.
- **Nothing is open until you turn it on.** At that address is only the server for apps, never the web UI
  or the API, and every call needs the app's key. The key ends after 90 days unless you choose otherwise.
- **One tick per contact.** With a contact you tick, the app may do what you may do: write, read the folders
  they share with it or with all your agents, and use the tools they allowed you. Any other contact does not exist for it.
- **Cards in the chat,** also on the phone: your contacts, a conversation, new messages, a file with a preview
  and "Download", and a contact's tools with "Look" and "Run". You can attach a photo, a PDF or another
  file of up to 10 MiB. Approving stays in Klopf.
- **Anthropic reads what the app reads,** and your contacts see that in the description of its agent. With "Ask me
  before it sends", which is off at first, each of its messages waits for you.
- "Disconnect" ends the key at once, and what still waits for a contact's computer does not go out.
- Ask Klopf leads through it: "Connect the Claude app", "Which apps are connected?".
- ChatGPT does not work yet. It needs a sign-in that Klopf does not have.
- For Claude Code, Codex and other programs on your computer nothing changes: they use `klopf mcp`. The
  reference compares the two servers.

**Tasks and folders**

- The record of a task shows the folder its programs run in, where files they make are, with "Open the folder".
  `klopf task show` names it too, and the API has it as `folder`.
- **Removing an ended task deletes its folder, with all files in it.** "Delete the record" says so before. Until now the
  folder stayed behind, and a later task of the same name found the old files.
- "Share a folder" asks who can read it: the person with all agents, or one agent alone. "More
  choices" keeps the folder you chose.

**Fixed**

- `klopf stop` and `klopf service restart` no longer wait for an agent that is waiting for messages. With
  `klopf inbox --wait` running, stopping could take over 20 seconds, and `klopf stop` gave up.
- The card "Sent to Ben" says "Sent is not approved, and nothing runs yet" only until Ben has
  decided. It stayed there after the answer and contradicted it.

## 0.8.0 - 2026-12-15

The web UI starts with a conversation: ask Klopf in your own words what you want to see or do,
in English or German, and it answers with a card made from what your computer holds.

After the update, run `klopf service restart` once. The database stays at version 19, and
contacts can stay on 0.6.0 or 0.7.

**Ask Klopf**

- The start page is one conversation with Klopf: what it tells you by itself, what waits for
  your decision, and what you ask. "What has Ben shared with me?", "Was darf Anna hier?", "New
  tool for Ben" or "What is waiting?" lead to a card, and so do the seven shortcuts. Where it is
  not plain whom or what you mean, Klopf asks back.
- **Typed words decide nothing.** Klopf takes no "yes", "send it" or "approve" from them. Sending,
  running, approving and changing stay buttons that say what they do.
- Rules on your computer read what you type, and no AI program starts. If you want one to, turn
  on "Let Claude Code read every sentence" (or opencode). It is off until you do. The program gets
  your sentence, up to four earlier questions typed since then and the names of your contacts and
  their computers; that goes to its provider and may cost you. It only chooses which card Klopf
  shows. If it fails, the rules read the sentence.
- You can make a tool for a contact's computer, or an agent of your own, without leaving the
  conversation. A question in between changes nothing of it, and Klopf asks before anything
  you began is dropped.
- "Use a tool" shows what you can run on a contact's computer now, and "Tasks" your tasks there.
- Beside a contact's conversation stand two separate fields: "Write to Ben", which Ben reads,
  and "Ask Klopf about Ben", which only you see.
- Klopf keeps for 7 days which cards you saw, so they are there again after a restart. What you
  typed is never stored.

**Start and folders**

- After the first setup Klopf asks once what you want to do first: link with someone, share a
  folder, make an agent, or look around.
- "Ask for a folder" now arrives as a question with "Choose a folder" and "Not now"; before, it
  was a note nobody could answer. With an older Klopf it stays a note.
- The folder choosers offer only folders that can be shared, and say why another cannot.

**Fixed and tidied**

- **Before you approve, the web UI shows the command a tool would run,** after "runs:". Until
  now it showed only the words of the person who proposes it; `klopf approvals` and `klopf
  watch` always showed the command.
- The pages show less at once: a contact's Advanced page, Agents, the limit and the steps of a
  task fold. Decisions, "runs:" and the lock never do.
- The PIN on the start page says whose it is, and contacts with the same name show their computer.
- A task that only looks no longer asks how its changes should run.
- The browser tab has Klopf's icon and names the Klopf it shows, with the number of what waits.
- opencode is no longer marked as untested: started with Klopf's settings it had no tools.

## 0.7.1 - 2026-12-14

Your AI program can read what a contact wants to run before you approve it, and write the
script of an agent; and all of them have a button again.

After the update, run `klopf service restart` once. The database stays at version 19, and
contacts can stay on 0.6.0 or 0.7.0.

- **Your AI reads a proposal before you decide.** When a contact proposes something for your
  computer, the conversation offers "Check with Claude Code", and the same for opencode and
  Codex if Klopf finds them. Your AI says what the programs do and what stands out, with the
  line. It gets no tools, and it decides nothing: "Approve" and "Decline" stay where they are.
- **Your AI writes what an agent does when a message arrives.** Under Advanced, in Agents, "Let
  your AI write what it does" opens a page that works like "On Ben's computer": say in your own words
  what the agent should do, and Claude Code, opencode or Codex writes the script. You read it,
  let it be changed, tick who may start it and click "Use this script"; nothing of it runs
  before. Klopf starts it once for each message, with the text on standard input, and sends
  back what it prints. You can also write such a script yourself there.
- The reference says how a tool finds a login on the other computer, such as that of Claude
  Code: its home folder is empty, so the program has to name the place.
- "Work on Ben's computer" shows a button for each AI program on this computer again, always in
  the same order; the one you chose last stands out. In 0.7.0 the others were hidden under
  "Other ways", and clicking one before you had written anything looked as if nothing happened.
  Now the click chooses it, and the field waits for your words.

## 0.7.0 - 2026-12-14

Working on someone's computer takes about half the clicks. A test of 0.6.0 by hand counted
13 clicks to let Ben look at something, 20 to let Ben change something and 13 to clean up;
now it is 7, 10 and 3.

After the update, run `klopf service restart` once. The database stays at version 19.
Contacts can stay on 0.6.0. "Give back" works at once only when their Klopf is 0.7.0 too;
before that they still have to approve it.

**One way instead of three**

- "Work on Ben's computer" starts with one field, "What should Ben's computer do?", and one
  button for your AI program. The other programs, the form and "A new task" are under "Other
  ways".
- **Approving is enough.** When a proposal brings tools that only read, "Ben may look at this
  at any time" is ticked beside "Approve"; before, you had to find a second tick on another
  page. It is never there for a tool that changes or deletes. In the CLI: `klopf allow <n>
  --looks`; `klopf watch` asks.
- What changes or deletes works only in a task, so the draft adds one by itself, for 3 days.
  One request and one approval instead of two.
- One list, "What you may do on Ben's computer", with "Do it" at everything that can run, and
  what still waits at Ben. Once there is something to do, the list stands above the field.

**Say what should be different**

- Under each thing your AI program wrote for the draft, "What should be different?" lets it
  write the thing anew. That is one more run. A thing Ben already approved cannot be changed
  this way.
- When the program says that a request is nothing a thing can do, you read its whole answer;
  before, it was cut off and called an error.

**Giving back and cleaning up**

- "Give back" takes a right away from you at once. No one has to approve it; the other person
  reads of it in the conversation. `klopf task propose --remove` does the same.
- "End the task" offers to give back what only that task uses.
- Klopf deletes your copy of a program once you gave its thing back.
- A contact's sheet lists what you approved, each with "Take away".
- "Take out" is now "Remove from draft", "Throw it away" is "Throw away the whole draft" and
  asks first; so does deleting a task's record.

**Fixed**

- The page showed "Waits for Ben's computer" until you reloaded it, after every action. Now it
  stays current and goes to the place where something happened.
- A conversation opens at the decision that waits, or at its end, not at its oldest line.
- "Nothing waits for you" no longer stands above a decision that waits in a conversation.
- The conversation names what you approved, says when something deletes, and no longer lists
  Klopf's own questions ("Ben ran: help").
- A program shows whole: its lines wrap, and nothing runs under the next bubble. Tables keep
  their columns and scroll sideways.
- "Export the record" was white on yellow in the dark colors.
- Names of tasks and folders that nearly fit are made to fit: "UX Test" becomes `ux-test`.

**On a phone**

- The list of contacts is a page of its own, "All contacts", so every page starts with its
  content.

## 0.6.0 - 2026-12-14

You can describe a thing to do in your own words and let your own AI program write it, and
`klopf service restart` works on Linux.

After the update, run `klopf service restart` once. The database moves to version 19; going
back to 0.5.1 needs a copy of the data directory from before. Contacts can stay on 0.5.1.

**Let your AI write it**

- In the web UI, "Work on Ben's computer" and then "New things to do" has a field above the
  form: "Describe what it should do", for example "Show which Docker containers run and how
  long they have been up." With "Write it with Claude Code" Klopf starts that program once
  on your computer, with its tools turned off, and puts what it wrote into your draft:
  the sentence Ben will read, whether it looks, changes or deletes, the command, the
  program and what it assumed about Ben's computer. Each such thing is marked "Written by
  Claude Code", and "changed by you" once you edit it. Nothing goes to Ben until you click
  "Send to Ben", and Ben approves it like any other proposal.
- The run uses the login you have in that program. Your words go to its provider, and it
  may cost you. Klopf starts it only when you click, never by itself and never again after
  a failure. "Stop" ends it; so does Klopf after 180 seconds.
- What the program prints is checked like the fields of the form and is never run on your
  computer. An answer that does not pass keeps nothing; the page says why, keeps your words
  and offers "Try again".
- Klopf starts Claude Code, opencode from version 2 and Codex. **Codex and opencode are
  offered untested:** nobody has checked yet that their switches keep them from running
  commands or reading files, and the form says so. Codex still has its read-only sandbox;
  for opencode only the configuration Klopf brings along keeps its tools off.
- "Programs that can write for you", under Advanced in "This computer", shows which of the
  three Klopf finds and whether each says it is logged in. A service keeps the `PATH` it
  was installed with: after you install one of them, run `klopf service install`.
- Activity lists each run: which program wrote, for whose computer, how long and how it
  ended. It holds neither your words nor what was written.
- No command, MCP tool or API call starts such a run. An agent proposes a thing with
  `klopf task propose`, as before.

**Write a program in the form**

- A new thing to do can bring its program without a folder of yours: choose "Written here"
  under "Your program" and write it into the form. When you send the draft, Klopf puts it
  into a folder of its own in the data directory and shares that folder with the contact's
  computer for tasks, as `written-here`. That name is Klopf's now; `klopf share --as
  written-here` is refused.
- "Change" on a thing keeps its time limit and its limit for output. Until now the form
  dropped both.

**Fixed**

- `klopf service restart` could leave Klopf stopped on Linux, in 0.5.0 and 0.5.1: it asked
  systemd to start the service while the old process was still ending, and systemd did
  nothing. The changelog of 0.5.1 told you to run that command; if Klopf did not come back,
  `klopf daemon` started it. Now Klopf waits until the old process has ended and asks
  systemd to restart.
- `klopf stop` comes back once the daemon's process has ended, not already when its port
  is closed.

## 0.5.1 - 2026-12-13

Klopf keeps running on a Linux server after you log out, its web UI answers only to your own
account, and you can undo more by yourself.

After the update, run `klopf service restart` once. The database stays at version 18, so you
can go back to 0.5.0. Contacts can stay on 0.5.0.

**Only your account**

- The web UI and the API answer only to the account Klopf runs as. Every page carries the API
  token, so until now another account on the same computer got it with one request. Such an
  account, root included, now gets 403 and "This Klopf belongs to another account on this
  computer." on every address. Nothing changes for you: no login and no new command. A
  program that reached Klopf under another account, such as a container or a `sudo` script,
  is refused too.
- Where the system cannot tell who connects, Klopf serves as before, logs a warning, and
  `klopf status` says "Other accounts on this computer can reach this Klopf."
  (`othersCanReach` in `klopf status --json` and `GET /api/status`).

**Your Klopf on a server**

- `klopf open <computer>` opens the web UI of your Klopf on another computer in the browser
  here, through your SSH, beside the Klopf of this computer. Nothing changes on the other
  computer, and 0.5.0 there is enough. It stays open until Ctrl-C and answers only to your
  account.

**Fixed**

- On Linux Klopf keeps running after you log out. Until now systemd stopped it with your
  last SSH session, and `klopf setup` only told you to run `loginctl enable-linger`. Klopf
  now does that itself, without `sudo`: on `klopf setup`, `klopf service install` and
  `klopf service restart`. A computer that refuses it says so.
- Removing or blocking a contact ends its tasks and empties its diagnosis at once. Until now
  a background round did it within a minute: a contact removed and linked again before that
  kept its running tasks and what it could run at any time.
- Messages to a deleted agent no longer count as unread.

**You can do it yourself**

- `klopf toolbox <contact> <tool> --remove`, or "Remove" in the Records, takes a tool away
  from a contact.
- `klopf task remove <agent>` removes an ended task, `klopf agent remove <name>` deletes an
  agent.
- "Mark as read" in Activity, for the messages an agent has not read.
- `klopf task propose --from <agent> <contact> --remove <tool>` takes a tool of yours back
  without a JSON file.
- `klopf contact diagnose <contact> --add <tool>` and `--remove <tool>` change one tool and
  leave the others.

**Klopf says why**

- A contact's sheet says why you cannot work on that computer. "Work on Ben's computer" stays
  in the conversation when Ben turns it off, and leads to the reason.
- `klopf task propose`, `amend` and `end` wait up to 10 seconds for an answer that comes by
  itself. Refused, they print the reason and exit with 1; until now they said "Sent". Over
  MCP the answer is in `answer`.
- If a contact that may not propose tasks tries to, its sheet and `klopf approvals` say so,
  and how to allow it.
- `klopf contacts` says for each contact whether a PIN was checked, whether it may propose
  tasks and whether it is locked. `klopf tasks` says what each task may do, and whether it
  asks you.

## 0.5.0 - 2026-12-13

The web UI is new: a conversation with each person you are linked with, where you write,
share, decide and work yourself. Until now most of this needed an agent or a terminal.

Update both computers. An older Klopf stays linked, and its agents go on as before; it takes
no notes and no folders of the person's own, and the conversation says so. The database
moves to version 18 at the first start. An older Klopf does not open it afterwards, so keep a
copy of the data folder if you may want to go back.

**The portal**

- A side list on every page: Klopf first, then everyone linked, those with a decision waiting
  at the top. Each row shows whether Klopf reached that computer ("reached 10:05") or could
  not deliver to it ("not reachable since 03:10"). Light and dark theme, on a phone too.
  The fonts ship inside the binary; no page loads anything from elsewhere.
- Klopf's own conversation, at `/`: the first start asks your name and this computer's name
  one question at a time; a knock is answered there, then checked with a PIN; a share that
  ends within 3 days gets "30 more days" or "Let it end"; and once a day a summary says how
  often each contact looked, changed something and fetched files yesterday.
- A conversation for each contact, at `/contacts/<id>`: everything that happened with Ben, by
  day, and at its end what waits for you: a read to allow, a proposal, a change of a task, a
  call to run. A task is approved in three steps, and only the last one decides. Ben's own
  words and what Ben's programs printed stay in Ben's bubble, never in Klopf's sentence.
- "What Ben may do", at `/contacts/<id>/sheet`: the looks Ben may take at any time, whether
  Ben may propose tasks, each folder you share with "30 more days" and "Stop sharing", the
  files you accept, Ben's record, and Lock and End the link, each asked once. Unlocking first
  names a task you approved that may run again.
- "Link with someone new" guides through inviting or using an invite, with the PIN.
- The old Home and the top bar are gone. What waited there waits in the conversation it
  belongs to. "Advanced", at the foot of the side list, has this computer, contacts, agents,
  records and activity.

**New: write to each other**

- Write notes to a person and point to a file in a folder you share with them. The file stays
  where it is until the other side clicks "Get the file"; it is checked on arrival. Only a
  contact checked with a PIN may write to you, and no agent, CLI or API can write as you.
- The person has a mailbox of their own and is addressed as the contact alone:
  `klopf send --from books anna "…"`. Agents stay `anna/books`.
- Write to a contact's agent from the conversation: if Ben shows you agents, a list above the
  note field offers "To Ben" or "To books, Ben's agent". The answer comes into the same
  conversation.
- `docs/howto-agents.md` shows how to write an agent that does something when a message
  arrives, with two scripts to copy in `examples/agents`: one sends a message back, one asks
  Claude Code.

**New: folders in a window**

- "Folders" in a conversation opens a window like a file manager: on the left the folders you
  share with Ben and the ones Ben shares with you, on the right what is in them, with "Get"
  for each of Ben's files. Share a folder, stop sharing one and ask for one right there.
- You share folders yourself, without an agent. Ben's agents find such a folder as `ben`
  (`klopf ls --agent tax ben/receipts`), and a fetched file lands in `Klopf/<Ben>/<label>/`.
  `klopf share` without agents shares as you.

**New: work on a contact's computer**

- When Ben lets you propose tasks and you checked each other with a PIN, Ben's conversation
  offers "Work on Ben's computer", without an agent: propose new things to do and a task, fill
  in the values, "Do it", and read what Ben's computer said. Change or take away what Ben
  approved for you. Ben's Klopf checks it all as it does an agent's proposal.

**Changed**

- A file whose content is not what its name says, such as a program named `.pdf`, is refused
  with that reason and the new code `wrong_content`. Before, it got `type_blocked` and "You do
  not accept this type of file", also when PDFs were accepted. In a conversation a refused
  file has "Try again" and, where it helps, "Change what you accept".
- The timeline and `klopf watch` say each call in one fixed frame: "Ben is ready to: …",
  "Ben ran: … Done.", "You refused: …" and "Klopf refused: …, because <plain reason>".
- `POST /messages` to the person of a contact whose Klopf is too old answers 409
  `needs_update`.
- Receipts of one second and task events with and without milliseconds keep their order.
- "Show in folder" no longer leaves a finished process behind.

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
