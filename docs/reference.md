# Klopf reference

The details behind the [README](../README.md): every command, the daemon and its service,
what happens when a message arrives, and where files and data go. The skill in
[skills/klopf](../skills/klopf/SKILL.md) covers the same for an agent.

## Commands

    klopf daemon             # start the daemon in the background; prints the web UI and its PID
    klopf stop               # stop it
    klopf logs [--lines 50] [--follow]   # what it wrote: the last lines, with --follow (-f) also every new one
                                         # -n is short for --lines
    klopf status [--json]    # own device ID, whether others can reach this computer, the PID,
                             # and a line when other accounts here can reach this Klopf
    klopf open <computer>    # the web UI of your Klopf on another computer, through your SSH, until Ctrl-C
                             # --remote-port <n>: Klopf's port there, if not 7557
                             # --local-port <n>: the port here; --no-browser: only print the address
                             # (see "Your Klopf on another computer" below)
    klopf version [--json]   # the version of this Klopf and of the running daemon
    klopf settings           # the limit; --limit <n> changes it, from 1 to 1,000; --json
                             # --name <name>, --device <computer>: your name and this computer's
                             # --picture <file>: your profile picture; --no-picture removes it
    klopf invite [--pin] [--json]   # create an invite: a link and a text line, with --pin also a PIN
    klopf link <string>      # link with an invite, or knock at an address
    klopf contacts [--json]  # contacts and pending knocks; for each contact whether a PIN was
                             # checked, whether it may propose tasks, and whether it is locked
    klopf agents <contact>   # the agents a contact shows you, as JSON lines
    klopf accept <contact>   # open the door for someone who knocked
    klopf decline <contact>  # decline a knock
    klopf block <contact>    # block a device: its knocks get no answer
    klopf agent add <name> [--description <text>]   # a new agent, hidden
                                                    # with the options of agent set: --nothing, --notify,
                                                    # --on-message, --cwd, --from, --minutes
    klopf agent list [--json]                       # the agents on this computer: who sees them, what a message does
    klopf agent set <name> --notify                 # or --nothing, or --on-message -- <command>
                                                    # --on-message without a command keeps the current one
                                                    # with --cwd <folder>, --from <contact>, --minutes <n>
                                                    # --from names every contact who may start it: the list
                                                    # replaces the current one
    klopf agent runs <name> [--limit 10]            # the last runs of its command, newest first
    klopf agent resume <name>                       # start a paused command again
    klopf continue <message-id>                     # a conversation past the limit may start it again
    klopf agent show <name> --to <contact>          # or --to-all
    klopf agent hide <name> --from <contact>        # or --from-all
    klopf agent remove <name>                       # delete an agent; the folders it shares end too
                                                    # show, hide, set and remove refuse tasks, diagnose
                                                    # and task agents: Klopf runs them itself
    klopf send --from <agent> <contact>/<agent> <text>   # a message; --reply-to <id> to answer
                                                        # with --reply-to, --failed: what they
                                                        # asked for did not work; the text says why
                                                         # <contact> alone: to the person, if they
                                                         # checked you with a PIN
                                                         # --deadline 30m: stop trying after 30 minutes
    klopf inbox --agent <name> [--wait <seconds>]        # new messages as JSON lines
    klopf request <id>                                   # the state of a sent message, fetch or ask
    klopf mcp --agent <name>                             # the MCP server for an agent on this computer, started by it;
                                                         # apps from outside have another, see "Two MCP servers"
    klopf hook --agent <name>                            # new messages for Claude Code's prompt hook

Apps from outside (see [Apps](#apps) below):

    klopf app reach --address <https address>   # open the way in for apps
                                                # --listen <ip:port>: where your tunnel or proxy finds
                                                # Klopf, at first 127.0.0.1:7560
                                                # without options: as it was before
    klopf app off                               # close it; the apps and their keys stay
    klopf app add <name> --for claude --to <contact>…   # a new agent for the app, and its key, shown once
                                                # --ask-first: each of its messages waits for you
                                                # --days <n>: the key ends then, 90 by default; --no-end
    klopf app list [--json]                     # the apps, and whether they can reach this Klopf
    klopf app key <name>                        # a new key, shown once; the old one ends now
    klopf app remove <name>                     # disconnect it; its messages stay

Shared folders:

    klopf share <folder> --as <label> --with <contact>[/<agent>]   # for 30 days; --days, --until, --no-end
                                                                   # --ask <path>, --hide <path>
                                                                   # --agent <name>: your agent that shares, when
                                                                   # this computer has more than one
                                                                   # makes the agent visible to the contact
                                                                   # not --as written-here: Klopf shares the
                                                                   # programs you write in the portal under it
    klopf shares [--received]                # what you share, or what others share with you
    klopf shares --agent <name>              # what klopf_shares gives this agent, as JSON
    klopf extend <label> --with <contact> --days <n>   # a new end date; a share that ended is active again
                                                       # --agent <name>: when two of your agents share a
                                                       # folder under this name
    klopf unshare <label> --with <contact>   # --agent <name>, as for extend
    klopf approvals                          # reads, proposals and calls that wait for your OK
    klopf allow <n>                          # allow one waiting read once, approve a proposal, run a call
                                             # --changes now|ask: required to approve a task
                                             # --looks: what it brings that only reads may run at any time
    klopf deny <n>                           # decline one waiting read, proposal or call
    klopf watch [--contact <contact>]        # decide proposals and waiting calls in this console,
                                             # one at a time; needs a terminal, Ctrl-C ends it
    klopf ls --agent <name> <contact>/<agent>/<label>[/<path>]     # list a shared folder
    klopf fetch --agent <name> <contact>/<agent>/<label>/<path>    # fetch one file
                                             # a folder the person shares directly: <contact>/<label>[/<path>]
    klopf send --from <agent> --ref <label>/<path> <contact>/<agent> <text>   # point to a file
    klopf ask --from <agent> <contact>/<agent> <note>              # ask for a folder
    klopf held                               # items held for your OK
    klopf release <n>                        # send one held item, for example m12 or a3
    klopf pass <n>                           # pass one held incoming message on to its agent, for example i7
    klopf discard <n>                        # discard one held item
    klopf contact hold-incoming <contact> on # messages from them wait for your "Pass on"; off again
    klopf contact get-files <contact> on     # get files their messages bring without asking you; off again
    klopf pin <contact>                      # a PIN to tell by phone; the other side runs verify
    klopf verify <contact> --pin <digits>
    klopf receipts [--contact <contact>]     # receipts of files you served and fetched
    klopf receipt show <id> [--json]         # one receipt; with --json, save it for receipt verify
    klopf receipt verify <file>              # check an exported receipt; needs no daemon

Tasks (see [Tasks](#tasks) below):

    klopf contact tasks <contact> on         # they may propose tools and tasks; off again. Only after a PIN check
    klopf toolbox <contact> [--json]         # the tools they may use here
    klopf toolbox <contact> <tool>           # one tool and its approved program
                                             # --version <sha256>: another version, and what changed
                                             # --remove: take the tool away from them
    klopf contact max-days <contact> <n>      # the longest task they may propose, 1 to 365; default 7
    klopf contact diagnose <contact> <tool>…  # read tools they may run at any time; --none: no more
                                              # --add <tool>, --remove <tool>: one more or one less
    klopf tasks [--json]                      # the tasks here, newest first: what each may do, and if it asks
    klopf task show <agent> [--contact <c>]   # a task, or diagnose (of one contact with --contact), with every call and change; --json
    klopf task lock <agent>                   # pause a task; task unlock <agent> again
    klopf task lock --contact <contact>       # lock everything from them; task unlock --contact again
    klopf task end <agent>                    # end a task here, for good
    klopf task remove <agent>                 # remove an ended task here, with its timeline and its folder
    klopf task export <agent> [--out <file>]  # the task, every program version and the timeline, as JSON
    klopf task propose --from <agent> <contact> <file>   # propose tools or a task from a JSON file
                                              # --remove <tool>, without a file: give it back; no one has to approve that
    klopf task amend --from <agent> <contact>/<task name> <file>   # new operations and more days
    klopf task end --from <agent> <contact>/<task name>  # end a task you proposed
    klopf task tools --from <agent> <contact>            # the toolbox a contact keeps for you, as JSON
    klopf task call --from <agent> <contact>/<agent> <op> [param=value …]   # a task's agent, or diagnose
                                             # call an operation and wait for the answer
                                             # --deadline 15m (at most 24h), --wait 60 (at most 600), --json

`klopf agent add <name>` and `klopf agent connect <name>` print the lines that connect an
agent, with the full path to `klopf` if it is not on your PATH; under Advanced, Agents shows the
same. Klopf does not write into the configuration of other programs:

    claude mcp add --transport stdio --scope user klopf -- klopf mcp --agent tax    # Claude Code
    codex mcp add klopf -- klopf mcp --agent tax                                   # Codex
    { "mcpServers": { "klopf": { "command": "klopf", "args": ["mcp", "--agent", "tax"] } } }

The JSON is for other MCP clients. [AGENTS.md](../AGENTS.md) tells an agent with a shell how
to install Klopf, set it up and connect itself.

`klopf mcp` offers fourteen tools: `klopf_contacts`, `klopf_request`, `klopf_status` and
`klopf_inbox` for messages, `klopf_shares`, `klopf_list`, `klopf_fetch` and
`klopf_ask_share` for shared folders, `klopf_set_picture` to propose a profile picture, and
`klopf_task_propose`, `klopf_task_tools`, `klopf_task_call`, `klopf_task_amend` and
`klopf_task_end` for tasks. Agents without MCP
use the CLI: every tool has a CLI command, listed in the skill. The Claude app cannot use `klopf mcp`:
see [Two MCP servers](#two-mcp-servers).

[skills/klopf](../skills/klopf/SKILL.md) is a skill that teaches an agent all of this: the
MCP tools, the CLI, linking, visibility, shared folders and the errors. For Claude Code, copy the folder
to `~/.claude/skills/klopf`.

Either path is enough on its own: MCP alone, or the skill with the CLI alone. Over MCP the
tool descriptions carry the rules on data from others, so the skill is optional there. It
still helps with what the tools do not cover, such as linking and errors.

First-run setup (your name and the name of this computer) happens with `klopf setup` or in
the web UI, where Klopf asks the two questions one after the other and stores nothing before
the second answer. After
it the portal asks once what you want to do first: link with someone, share a folder, make an
agent of your own, or look around. "Not now" ends the question; sharing a folder waits until
you are linked with someone.

To change either name later: `klopf settings --name <your name> --device <this computer>`, one
of the two alone is fine. Under Advanced, This computer, the card **Your profile** has both
fields and your picture: click it to choose a photo, which the browser crops to a square of 256
pixels and makes small enough. `klopf settings --picture <file>` takes a PNG, JPEG or WebP of
at most 45 KB, `--no-picture` removes it. Contacts see your picture instead of your initial,
and you see theirs; Klopf takes only those three kinds of picture, never SVG. An agent cannot
change your picture by itself: `klopf_set_picture` of `klopf mcp` only proposes one, and Klopf
asks you in its conversation, with the picture, **Use it** or **Decline**. In the Claude app
only the card of `klopf_profile` sets it, when you tap the picture there.

An address such as `ben/books` follows the name, so it changes when Ben renames himself.
`klopf_contacts` and `klopf agents` also give `to_id`, the same address by Ben's ID,
which never changes; agents keep that one in scripts and notes. Every linked contact gets the new names by itself, each when its
computer is online, and answers with its own, so both sides show the current ones. A contact
whose Klopf is 0.10.0 or older gets them only when one of you links again, for example with
`klopf link klopf:<their device ID>`; that changes nothing else.

The browser tab shows Klopf's icon and names this Klopf, such as "Klopf (Ben@dabox)", so that
the tabs of two computers can be told apart. The number before it counts what waits for you and
what is unread. Long names are shortened there; the side list has them in full.

## Klopf's conversation

The web UI opens with Klopf's own conversation: what belongs to no contact, and what you ask
Klopf in the field below it. Both stand in one stream, by time; the days before today fold
under "Earlier days". Each contact's decisions wait in their own conversation; Klopf's
conversation names who has some. What waits never folds: it stands at the end, or right above
the answer to what you asked last, and then the field names it ("1 decision waits").

- **A knock.** "Someone knocks. They call themselves Dana · Studio laptop. Klopf cannot
  know yet whether that is true." "Open the door" links (as `klopf accept`), "Not now"
  leaves the knock as it is for its 14 days without asking again, "Block" blocks the
  device (as `klopf block`).
- **The PIN check after opening.** "Check with a PIN" shows a PIN for 10 minutes, once:
  tell it by phone, and the other side types it in (`klopf verify` there). "Later" leaves
  it for Dana's sheet. When it was typed, the conversation says so.
- **A share that ends within 3 days.** "30 more days" extends it from today, "Let it end"
  keeps its date and stops reminding.
- **The daily summary,** made once a day from 6 in the morning: for yesterday, how often
  each contact looked at this computer, how often it changed something, and how many files
  it fetched from which folder.

- **A paused command,** with "Resume" (as `klopf agent resume`).
- **An invite that failed**: its PIN was typed wrong three times, or a computer whose Klopf
  is too old tried it.

What you answered stays in the conversation as Klopf's message; a PIN never does. What you
typed decides none of these: they are buttons.

**Ask Klopf.** The start page has eight shortcuts
(Contacts, Find files, Permissions, Use a tool, Tasks, New tool, New agent, The Claude app) and the field "Ask
Klopf". "What happens with what I type?" under it says where your words go. `/chat`, where
this was a page of its own, leads to the start page. The answer is a card made from what this
computer holds, and making it asks nobody: your contacts with when Klopf last reached them,
what a contact may do on this computer, what you may do on theirs as far as earlier answers
told, the folders a contact shares with you, your draft of tools for their computer, your
agents. "Use a tool" shows what you can do on a contact's computer now: the looks at any
time and the things of your running tasks there, each with the button "Do it on Ben's
computer"; "Tasks" shows your tasks there. To change something, the card leads to the page
that does it, and says before the
click whether opening that page asks another computer. Three buttons do more, and say so:
"Open “folder”" asks the contact's computer for the list of that folder, as the folders
window does, "Get" beside a file fetches it, and "Do it on Ben's computer" sends that one
call once, as "Do it" on the work page does; the answer appears in the card. Typed words are
read by rules on this computer, in English and German; unless you let a program lead (below),
typing starts no AI program. The rules understand a few plain wishes: "Who is connected?", "What has Ben shared
with me?", "What may Anna do here?", "Was darf ich bei Anna?", "New tool for Anna", "Create
an agent", "What is waiting?", "help", and in an open folder the name of a file or "the
CSV". They also go on from the card before: "and Carla?", "the other way round", "the second
one". Where it is not plain whom or what you mean, Klopf asks back: "Which Ben?", "Which
file?". "My laptop" is always your own, also where a contact's computer is called Laptop;
"Ben's laptop" tells two contacts named Ben apart. Typed words only choose what to look at: Klopf takes no "yes", no "send it", no
"approve", no "fetch it" and no "run it" from them, and says so. "Run a tool at Ben's" and
"my tasks at Ben's" lead to the two cards above, not to a new tool. "Mark messages as read"
shows what is not read yet: the messages your agents have not fetched, with "Mark as read"
for each agent, and the notes you have not seen. Only the button marks, and only what the
card showed. "Which agents does Ben have?" shows the agents Ben shows you, "Which agents do I
have?" your own. "Connect the Claude app" or "Which apps are connected?" leads to the card for apps:
before the first one its two steps, the address on the internet and the app, and afterwards each app with
a switch per contact. Typing connects and disconnects nothing. Where Klopf has no card, it names the page that has it ("Where are the
settings?", "an invite", "the records") with a link; "block Ben" is still no order, but the
card says on which page you do it. Where the rules do not understand a
sentence, the card offers "Understand with Claude Code" (or opencode), if Klopf finds that
program: one click starts it once, without tools, with that one sentence and Klopf's fixed
rules, and nothing else. The sentence goes to that program's provider and may cost you; the
card says so before the click, and has "Stop" while the program reads. Klopf asks for the
Sonnet model. The program only names one of Klopf's views; Klopf checks that answer, finds
the contact itself and makes the card. A wrong or missing answer changes nothing.

**An AI program can lead Ask Klopf.** The rules miss a lot, so under the field you can turn
on, once, "Let Claude Code read every sentence" (or opencode). It is off until you do, and
"Turn off" is beside it afterwards. While it is on, every sentence you type in that field
goes to the program first, with Klopf's fixed rules, what Klopf waits for, up to four earlier
questions with what Klopf showed for them, and the names of your contacts and their
computers. The earlier questions are only those you typed since you turned it on: turning it
off and on again, or choosing another program, starts anew, and so does a restart. What you
typed before goes to no program, except the one sentence shown above "Let Claude Code read
this and every sentence". Klopf adds no file, message, tool or script; if you type a filename
or paste text into the field, the program reads that too. The program sends this to its
provider, and it may cost you; the page says so before the click. The program answers with one line: a view from Klopf's list, that
the sentence belongs to what is open (then Klopf's rules read it, as for a tool you are
describing), that it is an order (then Klopf says where that is done), or no view, with one
short sentence that Klopf shows as the program's own and did not check. Klopf makes every
card itself, and sending, running, approving and changing stay buttons. If the program
fails, answers anything else, takes longer than 30 seconds or you press "Stop", Klopf's
rules read the sentence and the card says why. Buttons start no program, and beside a
contact's conversation no program reads. Klopf keeps which program you chose, also over a
restart.

Apart from that, "Understand with …", and "Write it with …" and "Let … change it" below, what
you type there goes to no contact, no agent and no AI program. What you type is kept in memory only and is gone when Klopf
restarts. Which cards you saw, of whom and when, Klopf keeps on this computer for 7 days, at
most 30 of them: after a restart they are still there, each shown as things are now, and a
tool or an agent you were making goes on with its draft. When someone is a contact no more,
the cards about them go within the hour, also without a restart, and drafts stay. "Show it now" beside an earlier card
shows it again. "Clear my questions" forgets all of it and keeps your drafts.

**A tool, made in Ask Klopf.** "New tool" asks what the computer should do and on whose
computer; you type it or use the field, and choose the contact with a button or their name.
The card then shows your draft for that contact, the same draft as on "Work on …'s
computer", with "draft, not sent yet". Words you type while the tool is in front are more of
what it should do; they are kept in memory and start nothing. Four buttons act, each as the
draft's page does: "Write it with Claude Code" (or another program Klopf found) starts that
program with your words and puts what it wrote into the draft, marked as written by it;
"Let Claude Code change “…”" under words about a change sends that tool and those words to
the program; "Stop" ends it; "Send to Anna" stands only under "The whole proposal", which
names every part of the draft, with the command of each tool and the program it brings. It
sends exactly the version you read: if the draft changed in another window, Klopf shows it
again and sends nothing, and a second click sends nothing twice. Typing "send it" or
"approve" only shows the whole proposal; "yes" does nothing. "Write it yourself", taking a
part out and throwing the draft away are on the draft's page, which has "Back to Klopf".
A question about something else pauses the tool: "Go on with: the tool for Anna" stays
under the field while something of it is begun. A tool for another contact is a second one; Klopf asks which to go on
with, and moves nothing from one draft to the other. "Cancel" asks what to leave: leaving
the tool keeps the draft. After "Send", the card says where it stands, from the messages:
not delivered yet, delivered and not decided, approved, declined. Approved is not run.

On the other side nothing is new: the proposal waits in the conversation with you, with
"Approve", "Decline" and the optional "Check with …". Their Ask Klopf names it under "What
waits?" with a link to that decision, and typing "approve" or "yes" there decides nothing:
the card says where the decision is made.

**An agent of your own, made in Ask Klopf.** "New agent" names the agents you have, each
with "View", and asks for a name and for what the new one should do with a message; you
type both in the card or in the field (one word is taken as the name, a sentence as what it
should do). The card says in one sentence what an agent is and what a tool is, and "an agent
for Anna" typed offers both. Five buttons act, each one thing and each as the Agents page or
the script's page does it. "Add agent" adds the agent hidden from every contact and with no
script; a name that is taken adds nothing and shows the agent that exists. "Write it with
Claude Code" (or another program Klopf found) starts that program with your words; what it
writes is a draft, "Not in use yet", with who wrote it and what it assumed. Writing it
starts nothing and shows the agent to nobody. "Let Claude Code change the draft" under
words about a change sends the script and those words to the program. "Use this script"
stands only under the whole script, with "Who may start it": it puts in use exactly the
text you read, for the contacts you ticked (nobody is fine), and shows the agent to nobody.
If the script changed since, Klopf shows it again and uses nothing; a second click does
nothing twice. "Show it to Anna" and "Hide it from Anna" under "Who can reach …" change who
sees the agent, and nothing else; that part names for each contact whether they see the
agent and whether a message from them starts the script. Typing "use it", "yes" or "make it
visible" does none of this: "use it" only shows the script. There is no button that runs a
script to try it; a contact who sees the agent writes to it as to every agent. Naming a
folder in your words shares no folder and does not keep a script inside it: a script runs
as you. "Write it yourself", throwing a script away, stopping its use and deleting the agent
are on the script's page and the Agents page, which have "Back to Klopf". One thing is
in the making at a time: a tool asked for while an agent is begun, or an agent while a tool
is, is a question ("One thing at a time"), whether Klopf's rules or an AI program read your
words. What you said of it already stands in its card either way: the name in "a new agent
named books", and what the tool shall do after "that" or a colon. The card names what you would lose, such as a name or words that are in no draft yet,
and neither is dropped without your click.
"Cancel" asks what to leave; leaving keeps the agent and its script as they are.

**A question about one contact, beside their conversation.** Under a contact's conversation
are two fields, and one shows at a time: "Write to Ben" and "Ask Klopf about Ben". The
first is the note field: what you type there and send goes to Ben. The second is private:
it has a dashed frame and says "Not to Ben. Only you see this.", its button is "Ask Klopf",
and what you type there goes to nobody and is written nowhere. So "Was darf Ben?" under
"Write to Ben" is a note that Ben reads, and the same words under "Ask Klopf about Ben" get
a card that only you see. Klopf never switches the field for you, and switching moves no
text. Here every question is about this contact: one that names nobody means them, and one
that names somebody else gets a card that says so and names the way to that conversation,
without taking your question along. The cards are those of Ask Klopf (what they may do
here, what you may do there, their folders, a file and "Get", what waits from them). A tool
or an agent is not made here, and no AI program reads here: the card has one button that
opens Ask Klopf for it. Klopf keeps these questions as it keeps Ask Klopf, apart for each
contact, until "Clear these questions". "Open larger", the sheet and the work page opened
from a card show "Back to Klopf" or "Back to what you asked Klopf about Ben" until you
are back.

A contact's conversation also holds what waits for your OK from that contact: a message or
an ask for a folder held before it is sent, a message from them held before your agents get
it (their words first, then Klopf's question, then "Send", "Pass on" or "Discard"), an ask
of one of their agents for a folder, with "Share a folder" and "Dismiss", and an ask of their
own, with "Choose a folder" and "Not now".

**Who shares.** A folder you share from Klopf's page is yours, under your name alone: Ben's
agents find it as `ben`, not `ben/<agent>`, and a file from it lands in
`Klopf/<Ben>/<label>/`. If you have agents, the guide asks "Who shares it with Ben?", with
You first; one of your agents shares it under that agent's name. Without agents, you share.
`klopf share` without `--agent` and without agents shares as you, too. A Klopf before this
version cannot take a folder you share yourself, nor notes: once it has connected, Klopf
says that Ben needs to update Klopf instead of sending.

**Notes.** At the foot of a contact's conversation you write to that person: a note goes
to Ben in person, and Ben reads it in the conversation with you. Both sides
must have checked each other with a PIN; until then the foot says so and links to the
check. If Ben shows you any of Ben's agents, a list above the field says who gets the note: "To Ben",
or an agent, "To books, Ben's agent". The agent finds it in its inbox, from you in person
(`anna`, not `anna/<agent>`), and what it answers comes into the same conversation under its
name. "Answer books" under it chooses books in the list, unless it is chosen already. If Ben has set a command for messages to that agent, your note
starts it as a message from one of your agents would. Agents that Klopf runs for tasks are
not in the list. An agent can open a file you point to only if you share that folder
yourself, with it or with all of Ben's agents.
The paper clip points to a file in a folder you share with Ben: it opens the folders
window (below) with "Choose" at each file, and the file stays where it is until Ben fetches
it. A note from Ben with a file comes with Klopf's question
"Get the file" or "Not now"; nothing is fetched before you answer, unless you chose "Always
get files from Ben" (see [Files](#files)). A fetched file lands in
Klopf's folder for fetched files, checked on arrival, with a receipt for both of you, and
"Show in folder" opens it on this computer. When a file is refused, the conversation says
why: its type is not one you accept from Ben (with a link to change that), Klopf takes that
type from nobody, or its content is not what its name says. "Try again" fetches it once
more. A new note counts at the contact in the side list until
you open the conversation, and with "Tell me when something waits for me" on, a notice
says "Ben wrote to you." or "Ben sent you a file.", never the note's words. If two of your
agents share folders under the same name with Ben, neither can be pointed to: stop sharing
one, or share it again under another name. Agents write to the person the same way, as
the contact alone: `klopf send --from books anna "…"`. No agent can write as the person.
A note between two people is in no agent's inbox and not in Activity; one to an agent is in
that agent's inbox and, on its computer, in Activity.

**Work on Ben's computer.** When Ben lets you propose tasks ("may propose tasks" on
Ben's side) and you checked each other with a PIN, the head of Ben's conversation offers "Work on
Ben's computer". As long as you may do nothing there, the page starts with one field, "What should Ben's computer do?", and one
button for each AI program Klopf found, which writes it from your words (see "Written with
your AI" below). Under "Other ways" are "Write it yourself" and "A new task".

What you put together is a draft, "What goes to Ben", which stays at the top of the page
until "Send to Ben"; "Remove from draft" takes one part out, "Throw away the whole draft"
(asked once more) everything. What changes or deletes works only in a task, so Klopf adds
one by itself when the draft gets such a thing: for 3 days, named after the thing, with your
words as what Ben reads. You can change or remove it, and it goes again with its last thing.

"What you may do on Ben's computer" is one list. Once something is in it, it stands above the
field, so "Do it" is at hand; "Ask for something new" leads down to the field:

- *At any time*: what Ben lets you look at without a task.
- *Each of your tasks*: what it is for, its last day, each thing it may do, "Change the
  task" and "End the task".
- *Approved, but not in a task*: with "Ask for a task", since it cannot run without one.
- *Waits at Ben*: what you sent and Ben has not decided.

A thing has a field for each value left open and "Do it". What the program printed comes
under "Ben's computer said", there and in the conversation, without a reload. "Change" opens
the form the thing was made with (the short name stays, so Ben sees a new version of it).
"Give back" takes the right away from you at once: Ben is not asked, and reads in the
conversation with you what you gave back. Klopf also deletes your copy of
a program you wrote here for it. "End the task" asks once more and offers, ticked, to give
back what only that task uses; a thing a running task uses goes back only that way, or once
the task is changed. Klopf asks Ben's computer by itself what you may do: when you open the
page, and after each of Ben's decisions. "Ask again" does it at once.

"Write it yourself" opens the form: a thing is one sentence with each value in braces
("Read when the certificate of {domain} expires"), whether it looks, changes or deletes, a
short name (a name that nearly fits is made to fit), the command one part per line, and, to
bring a program of yours (`{program}` in the command), either "Written here", where you write
the program into the form, or a file in a folder you share with Ben's computer for tasks;
then the kind of each value. A program written here stays in the draft, where "Show the
program" unfolds it and "Change" opens it again. When you send the draft, Klopf puts it into
a folder of its own and shares that folder, as `written-here`, with Ben's computer for tasks,
so you need no folder of yours. A task names the things it may do, each value fixed for good
or left open. Ben approves it as an agent's proposal. Only the portal does this as you; no
agent, API call or CLI command can.

**Advanced,** at the foot of the side list, holds the rest with tabs: "This computer"
(the way into "Link with someone new", with the plain forms for an invite and a link folded
under "Without questions", your address and "Only link
with people I invited", "Tell me when something waits for me", and "Programs that can write for you"),
Contacts, Agents (one line for each agent, which opens), Records (each
task's record, with its steps folded, and the toolbox) and Activity (every message, file and
run). What Klopf and a contact's Klopf send each other for tasks is told in the conversation
and in Records; Activity shows it with "Show: Steps of tasks". Two contacts of the same name
are told apart there, and in Agents, by their computer: "Ben · Laptop". Activity names
each agent of yours with messages it has not read yet; "Mark as read" there counts them as
read, and the agent does not get them in its inbox any more. The messages of a deleted agent
stay in Activity and do not count as unread.

**Link with someone new,** at the foot of the side list, asks who has the invite. "I invite
someone" makes an invite with a PIN (`klopf invite --pin`): a button copies the invite, the
PIN shows in large digits to tell by phone, and the page waits until the other side has
typed it. "I have an invite" is one form for the invite and the PIN together. An invite
without a PIN is under Advanced and in `klopf invite`.

**Folders,** in the head of a contact's conversation, opens a window over it
(`/contacts/<id>/folders`), laid out like a file manager. On the left are the folders you
share with Ben, each with ✕ to stop sharing it (asked once more), and "＋ Share a folder"
below them: on the right you open folders of this computer as in a file manager, choose one (a folder
that cannot be shared, such as your home folder, says why instead),
see what it holds, keep or change the name Ben sees, choose whether Ben and all of his agents can read it or one agent alone, pick 7, 30 or 90 days or no end date,
and "Share" (hiding files or asking first is under "More choices"). Then come the folders
Ben shares with you, and "＋ Ask for a folder", a note to Ben written there, since another
person is asked with words. In Ben's conversation with you it also waits as a question, with
"Choose a folder" and "Not now"; you are not told of "Not now". A Klopf from before this
shows Ben the note alone. On the right is
what is in the chosen folder: one of yours shows what Ben sees in it, by the same rules as
Ben's reads, and one of Ben's is listed from Ben's computer, with "Get" for each file and,
once it is here, "Show in folder". Folders come first; a click on one goes into it, and the
path above leads back. While a file is on its way the row says "Getting it…" and changes by
itself. Escape or ✕ closes the window.

On Ben's sheet each folder you share opens the window at it, and "Share a folder" opens it
ready to choose one. "Share a folder" on an ask from Ben's agent asks three questions: which
folder, for how long (30 days, 90 days or until a date) and whether some files ask first,
ticked from a list of the folder's files or typed. A summary names the folder, the person,
the last day, what asks first and the name the other side sees; nothing is stored before
"Share". The share is for all of the contact's agents. The agent of yours that was asked
shares it. Without an ask, the guide first asks "Who shares it with Ben?" if you have agents
(see "Who shares" above). Sharing without an end date, hiding files and
choosing the agents are under "More choices" and in `klopf share`.

**A contact's sheet,** "What Ben may do" in the head of Ben's conversation
(`/contacts/<id>/sheet`), shows what Ben may do on this computer: everything you approved,
in one list, with the box "At any time" beside each tool that only reads, and "Take away"
(asked once more; first end
the task that uses it), whether Ben may propose tasks and for how many days at most, and each
folder you share with Ben, with "30 more days" and "Stop sharing" (which asks once).
"The record" leads to the tasks. Folded under "Files from Ben" are the switch "Get files from Ben without asking me", the folder those files
land in, how much of the quota they use, and the types you accept; under "Messages with your
agents", once you have an agent, the two switches that let Klopf ask you before a message
goes out or comes in. "If something feels wrong" locks
everything from Ben, or ends the link (asked once; the CLI has no command for it). Until a PIN was
checked, the sheet starts with "Show a PIN" and a field for the PIN Ben tells you. The
nickname, the device ID, which agents Ben sees and shows, the folders in detail (through which
agent, exceptions, ended ones) and blocking are under "Advanced" (`/contacts/<id>/advanced`).

**Equal looks in a row,** such as a program of Ben's that reads the disk every minute, show
once in the conversation: the last, with "The same 7 times before" above it, which opens.

**A locked contact** shows a dark line under the head of the conversation: everything from
Ben is locked, no call runs and no proposal is taken. Klopf asks whether to let Ben work
again. When a task you approved could run again, "Unlock Ben" first names it ("One thing
first.") and unlocks only with "Yes, unlock"; without one it unlocks at once. "Keep it
locked" changes nothing. A lock has no end date.

## The daemon

`klopf daemon` starts the daemon as a process of its own and returns once it answers. It
runs in a process group of its own, without a terminal, so closing the shell or the
terminal window does not end it. What it writes goes to `klopf.log` in the data directory
(mode 0600); at a start, a log over 10 MiB moves to `klopf.log.1`. `klopf logs` prints the
last 50 lines, `-n` another number, and `-f` keeps printing new lines until Ctrl-C.
`klopf stop` asks the daemon through the local API to stop, as Ctrl-C would, and waits
until its port is closed and its process has ended, at most 20 seconds. An agent or an app that
waits for new messages does not hold it up. If the port is
taken, `klopf daemon` says so and ends with exit code 1.

`klopf daemon --foreground` runs in the terminal as before and writes to it, until Ctrl-C
or SIGTERM.

The web UI and the API answer only to the account the daemon runs as. Another account on the
computer, root included, gets 403 and "This Klopf belongs to another account on this
computer."; run `klopf` without `sudo`. Where the system cannot tell who connects, Klopf
serves every account, and the log and `klopf status` say so.

**Your Klopf on another computer,** such as a server without a screen: `klopf open dabox`
opens its web UI in the browser here, at an address of its own such as
`http://dabox.localhost:7570/`, beside the Klopf of this computer. `dabox` is what you type
after `ssh`: a name from `~/.ssh/config` or `<account>@<computer>`. You need an SSH sign-in
there with the account Klopf runs as; that computer needs no change, and no Klopf has to run
here. `ssh` asks for a password in the terminal if it needs one. The page works until Ctrl-C
or until the connection ends, and the command says which.

Everything on that page belongs to the other computer: its contacts, its folders and paths,
"Show in folder", and what you allow. Whoever can sign in there can do the same with `klopf`,
so this gives nobody anything new. While it is open, the address answers only to your account
on this computer, like Klopf itself, but programs of your account reach that Klopf too; close
it when you are done. The port is the first free one from 7570, or `--local-port`. If `ssh`
gets through and Klopf does not answer, the command says whether nothing runs on that port
(`--remote-port`), something else does, or Klopf belongs to another account there.

`klopf setup --name <your name> --device <this computer>` does the first-run setup without
the web UI: it installs the service, starts the daemon, stores the two names and prints
the next step. On a terminal it asks for the names when the flags are left out. Run again,
it changes nothing and says so.

`klopf service install [--json]` makes the daemon a service of your user: a LaunchAgent in
`~/Library/LaunchAgents/klopf.daemon.plist` on macOS, a systemd user unit in
`~/.config/systemd/user/klopf.service` on Linux. It runs as you, never as root, starts when
you log in and starts again after a crash, not after `klopf stop`. The service file keeps
the `PATH` of the shell that installed it, so a command such as `claude` under "When a
message arrives" is found; run `klopf service install` again after your `PATH` changes.
`klopf service restart` stops the daemon, waits until its process has ended and starts it
again, for example after an update (on Linux with `systemctl --user restart`: in 0.5.0 and
0.5.1 it could leave Klopf stopped there, and `klopf daemon` started it again);
`klopf service status` shows it; `klopf service remove` stops the daemon and removes the file, and your data stays.
With a service installed, `klopf daemon` starts the daemon under it.

On Linux systemd stops a user's services at logout unless linger is on for the account. So
`klopf setup`, `klopf service install`, `klopf service restart` and `klopf daemon` with a
service installed turn it on (`loginctl enable-linger`, for your own account, without
`sudo`). Klopf then also starts with the computer, before anyone logs in. Linger holds for
the whole account: other user services you have enabled keep running too. Where the
computer refuses, Klopf says so and stops at logout until someone with admin rights runs
`sudo loginctl enable-linger <account>`. `klopf service remove` leaves linger on, since
something else may need it; `loginctl disable-linger` turns it off. Without systemd,
`klopf setup` says so, starts the daemon as `klopf daemon` does, and you start it again
after a restart.

`--json` prints one JSON line instead of text, so an agent with a shell can do the setup
for its user: on `klopf setup --json`, `klopf service install --json`,
`klopf status --json`, `klopf version --json`, `klopf settings --json`,
`klopf invite --json`, `klopf link --json`, `klopf contacts --json`,
and `klopf agent list --json`; and to read tasks, `klopf tasks --json`,
`klopf task show --json`, `klopf toolbox --json` and `klopf task call --json`. `klopf link
--json` asks for no PIN; check it with `klopf verify`. `klopf agent list --json` prints one
JSON line per agent. `klopf receipt show --json` is
different: it saves the receipt as a JSON file in the current folder and says where.

## When a message arrives

[How to write an agent that does something](howto-agents.md) goes through this step by step,
with scripts to copy.

Each agent has a choice under Advanced, in Agents: nothing happens, you get a notice, or Klopf
runs a command. The command is a program and its arguments, one per line; no shell reads
it. It learns only two things from Klopf: `KLOPF_AGENT`, the agent's name, and
`KLOPF_NEW`, the number of new messages. It reads the messages itself, through the MCP
server or `klopf inbox`. Only contacts you verified with a PIN and ticked under
"Started by" (`--from`) can start it. With none ticked, Agents and "This computer" under Advanced and
`klopf agent add`/`set` say that no contact may start it yet, and a message that starts
nothing gives a notice that says why. `--from` names every contact who may start it: the
list replaces the current one, so name the others again to keep them.

**What the sender hears.** With "Tell the sender when this agent works on their message", in the
same form, the sender reads in place of "Delivered" what became of a message that started the
command: "books is working on it." after three seconds, and if no answer came, "books has
finished. No answer has come." or "books stopped before it was done." Never why. An answer
to the message (`--reply-to`) ends it, and "is working on it" ends by itself when the run's time
is over. The switch is on for a command you set up from now on and off for one from before;
the CLI has no option for it. Klopf says nothing to a contact who may not start the command,
while "Show me messages from Anna before my agents get them" or "Ask me before anything is
sent to Anna" is on, and of a message you passed on. Both computers need a Klopf that knows
it. For agents it is `progress` (`working`, `finished`, `stopped`) in `klopf_status`, in the app's
`klopf_conversation` and in `klopf request <id>`. The app's cards show the same sentences.

One limit brakes a command that starts too often, 60 unless you change it, from 1 to
1,000, under Advanced in Agents or with `klopf settings --limit <n>`. No agent can change it.
After that many starts in an hour the command pauses until you resume it, in Klopf's
conversation, under Advanced in Agents or with `klopf agent resume`. After that many messages in one conversation the
next ones start nothing until you continue it: "Continue" on its page,
`klopf continue <message-id>` with the ID of any of its messages, or
`POST /api/conversations/{id}/continue`; each allows as many again. A change of the limit shows in Activity and gives a notice.

The other settings have no CLI command. "Only link with people I invited" and "Tell me when something
waits for me" are under Advanced, in "This computer"; the folder for received files, its space per contact and
sharing only with verified contacts are set with `PUT /api/settings` (`inboxDir`,
`inboxQuotaMb`, `verifiedOnly`). The switches also go through `PUT /api/settings`.
What the command prints goes to `runs/<agent>.log` in the data directory (the newest run,
at most 1 MiB); Agents under Advanced shows its last 20 lines under "Output of the last run".

**A script your AI writes.** You need not write the command yourself: "Let your AI write what
it does" under Advanced, in Agents, opens a page for the agent that works like "On Ben's
computer". Say in at most 2,000 characters what the agent should do with a message ("Answer
disk with how full the disk is.") and click "Write it with Claude Code". Your AI program runs
once, as described under "Written with your AI", with its tools turned off. What it wrote
waits under "Not in use yet" with its text, whether it looks, changes or deletes, and what it
assumed about your computer; "What should be different?" lets it write the script anew, and
"Change" opens it in a form. Nothing of it runs until you tick who may start it and click
"Use this script". Klopf then uses exactly the text you read; if it changed meanwhile, it
says so and uses nothing.

Such a script differs from a command of your own: it knows neither the inbox nor `klopf`.
Klopf starts it once for each message, with the text of the message on standard input, and
sends back what it prints, at most 16,384 bytes. When it fails or prints nothing, the sender
gets "That did not work. Please try again later.", marked "Did not work", and never the
reason; that is in the log.
It runs as you, with your environment and in the agent's folder, so it can do everything you
can: read it before you use it. A message counts as read before the script starts, so none
runs it twice. Messages that waited in the inbox are answered at the next start too. Klopf
passes over, without an answer, messages from a contact who may not start it, an agent's
answer to a message (two programs would write to each other without end) and those of a
conversation past the limit. The time limit of the run counts for all messages of a run
together. "Stop using it" turns it off and keeps it; a new text in use is a change of the
command, recorded and told like any other. The script is the file `scripts/<agent>` in the
data directory. Only these pages of the portal write or use a script; no CLI command, MCP
tool or API call does.

To start Claude Code, use `claude -p` with the prompt first and the Klopf tools allowed
after it. Without `--allowedTools` every Klopf tool call is refused, because no person is
there to allow it. With the prompt after `--allowedTools`, Claude Code reads the prompt as a
tool name and stops:

    claude
    -p
    New Klopf messages. Read them with klopf_inbox and handle them.
    --allowedTools
    mcp__klopf

`mcp__klopf` allows all Klopf tools; `mcp__klopf__klopf_inbox` allows only reading. Any
other tool the agent needs goes after `--allowedTools` too, one argument each, such as
`Bash(cargo bench *)` or `Write`; without a person, Claude Code refuses every call that
would ask. Reading needs no entry inside the folder of the command; for another folder,
such as `~/Klopf` with fetched files, add `--add-dir` and the folder. The folder of the
command needs the MCP configuration above in its `.mcp.json`.
`permissions.allow` in the folder's `.claude/settings.json` is no replacement: Claude
Code ignores it in a folder you have not trusted once.

In a Claude Code session you run yourself, the prompt hook shows new messages at your
next prompt. Put this into `.claude/settings.json`:

    { "hooks": { "UserPromptSubmit": [ { "hooks": [
      { "type": "command", "command": "klopf hook --agent review" } ] } ] } }

`klopf hook` never waits and always ends with exit code 0, also when the daemon does not
run, so it never blocks a prompt. It marks a message as read only after printing it, so a
hook that gives up loses nothing. A message it shows is read: it does not come back
through `klopf_inbox`.

Ben's sheet ("What Ben may do", in the head of Ben's conversation) has the switch "Show me
messages from Ben before my agents get them."
With it on, Ben's messages wait in Ben's conversation with their full text until you click "Pass on" or
"Discard". Ben is not told. Proposals and calls to `tasks`, `diagnose` and task agents are
not held: Klopf reads them itself, and the toolbox and the task's approvals decide them.

## Two MCP servers

Klopf has two, for two kinds of programs. Six tools have the same name in both and do not take, return
or mark the same.

| | For agents on this computer | For apps from outside |
| --- | --- | --- |
| Who uses it | Claude Code, Codex and other programs here | The Claude app, on the web, the desktop and the phone |
| How it is reached | The program starts `klopf mcp --agent <name>` and talks to it over stdio | Anthropic calls `https://<your address>/mcp`, with a key |
| Set up with | `klopf agent add`, or the page Agents | `klopf app reach` and `klopf app add`, or the page Apps |
| On the internet | No | Yes, once you turn it on |
| Whom it knows | Everyone you are linked with | The contacts you tick for it |
| `klopf_inbox` | Marks what it returns as read, waits at most 60 seconds | Marks nothing, `klopf_seen` does; waits at most 25 seconds |
| `klopf_request` | Points to a file in a folder you share: `ref_share`, `ref_path` | Takes the text of a file along: `file` |
| A contact's file | `klopf_fetch` stores it and returns the path on this computer | `klopf_read` returns the text or the image |
| A contact's tools | Proposes tools and tasks and calls those of its own tasks | Uses the ones you may use, and proposes nothing |
| In both | `klopf_contacts`, `klopf_inbox`, `klopf_list`, `klopf_request`, `klopf_set_picture`, `klopf_status` | the same names |
| Only there | `klopf_ask_share`, `klopf_fetch`, `klopf_shares`, `klopf_task_amend`, `klopf_task_call`, `klopf_task_end`, `klopf_task_propose`, `klopf_task_tools` | `klopf_conversation`, `klopf_file_part`, `klopf_folders`, `klopf_look`, `klopf_picture`, `klopf_profile`, `klopf_read`, `klopf_request_attached`, `klopf_run`, `klopf_seen`, `klopf_tools`, `klopf_upload` |

Each is an agent of its own, with its own name, inbox and folders. A connector belongs to your whole Claude
account, so Claude Code on this computer may show the tools of both. They are then two agents of yours: an id or
a folder of one is not for the other. To keep them apart, turn the connector off in Claude Code.

`klopf mcp` and `klopf agent connect` refuse the name of an app, because an agent here would take the
app's unread messages away.

## Apps

The Claude app, also on a phone, can be one more agent of yours: it writes to the contacts you
choose and reads their answers. It calls Klopf over the internet, so it needs an HTTPS address that
leads to this computer, from a tunnel or proxy that you run, such as Tailscale Funnel, NetBird's reverse
proxy or your own.

[Connect the Claude app](apps.md) goes through it step by step. The page Apps, under Advanced, has the same steps
for Tailscale, NetBird and a domain of your own, with your values filled in, and one card per app. In a terminal:

    klopf app reach --address https://klopf.example.org
    klopf app add claude-app --for claude --to ben

`klopf app add` prints what to enter in Claude, under "Add custom connector": the address, which ends
in `/mcp`, and the request header `authorization` with the key. Where Claude offers "API key" and "Send as
Authorization: Bearer", enter the key without `Bearer `. Klopf shows the key once and stores only
its hash.

- **What is there:** one path, `/mcp`, on a port of its own. The web UI and the API are never at that
  address. Without the key every call gets the same 401, everything else a 404.
- **Where Klopf listens:** `127.0.0.1:7560`, or with `--listen` another address of this computer in a
  private network or VPN (`10/8`, `172.16/12`, `192.168/16`, `100.64/10`, `fc00::/7`). It refuses
  `0.0.0.0` and public addresses, because this last stretch is plain HTTP. If the address is not there
  yet or the port is taken, Klopf tries again every 10 seconds.
- **What the app can do:** eighteen tools, which are not those of `klopf mcp` (see [Two MCP servers](#two-mcp-servers)).
  `klopf_contacts`, `klopf_inbox` (which marks nothing as read),
  `klopf_seen` (which does), `klopf_conversation` (the last 50 messages with one contact), `klopf_request` and
  `klopf_status` for messages, `klopf_folders`, `klopf_list` and
  `klopf_read` for files, `klopf_tools`, `klopf_look` and `klopf_run` for the tools on a contact's computer, `klopf_profile` for your name and picture,
  and `klopf_file_part`, `klopf_upload`, `klopf_request_attached`, `klopf_picture` and `klopf_set_picture`, which only a card uses. It cannot approve or release anything, share a folder of yours, propose tools or tasks, or
  change a setting; only you change your picture, on its card.
- **Cards:** an app that knows MCP Apps (`io.modelcontextprotocol/ui`), such as Claude, shows contacts, messages, tools, folders,
  files and where a message or a tool stands as small pages in the chat. Every tool that the model sees has one. On them you can
  write, mark messages as read, run a tool, look through a folder, save a file of up to 10 MiB through the app, and
  attach one to a message: PDF, Office and OpenDocument files, images and text. An attached file waits in memory until its
  message goes, for at most 10 minutes. They
  approve nothing, and load nothing from elsewhere but Claude's typeface, from `assets.claude.ai`, where Claude tells them to. What a card shows passes through the app's provider too.
- **What it reads:** the folders its contacts share with the app's agent or with all your agents. One shared with another
  agent only stays closed. `klopf app list` shows them. Each read is a fetch: the
  file lands in the folder `Klopf`, with the same checks, receipts and "Ask me first". The app gets text, 200,000
  characters at a time, PNG, JPEG, GIF and WebP up to 3 MiB, and of anything else name and size.
- **Which tools it uses:** those on "What you may do on Ben's computer", for contacts it knows and that you checked with a PIN.
  `klopf_look` runs one that only reads, `klopf_run` any. The call goes out as the app's agent and counts in its limit. The
  contact's Klopf checks the values and can ask its person first. After 10 seconds without a result the app gets the state,
  and `klopf_status` has the result later. It is no message and is in no inbox.
- **What it gives:** `klopf_request` takes a text file of at most 100,000 bytes with the message (txt, md, csv, tsv, json, yaml, yml,
  toml, log). Klopf writes it into `apps/<agent>/<the contact's device ID>/` in the data directory and shares that with all of the
  contact's agents as `from-<agent>`, until the app's key ends. `klopf app remove` ends the share and deletes the folder. If
  you stop the share yourself, its files stay closed, and the next file opens a new one. All files an app gave, with those that
  wait for Send, take at most 500 MB. A taken
  name gets `-2`, `-3` and so on. The file of a held message is in no folder until you send it; `klopf held` shows the text of a text file of
  at most 100,000 bytes, and name and size of any other.
- **Whom it knows:** the contacts named with `--to`. Anyone else gets the answer of someone who does
  not exist, and cannot write to the app. `klopf agent show` and `klopf agent hide` change them at once, for
  old messages too. A message or a call that still waits for a contact's computer does not go out any more once you hide the app
  from that contact or disconnect it. "All contacts" is refused.
- **Its messages go at once.** With `--ask-first`, or "Ask me before it sends" in its card on the page Apps, each one waits for
  you in the conversation and in `klopf held`. It can then open only files whose names the contact's Klopf has listed, as with the
  contact's hold switch: a made-up name would be a message too. The card also moves the end of its key.
- **In person:** a contact takes messages to itself, without an agent, only after you checked each other with a PIN. Before
  that the app can write to the contact's agents.
- **Limits:** the limit of `klopf settings` counts its messages in an hour, 60 unless changed. 4 calls at
  the same time, 1 MiB each. `klopf_inbox` and `klopf_read` wait at most 25 seconds.
- **Unread:** a message to an app counts as unread until the app marks it, and an app looks only when you ask it. "Mark as
  read" in Activity does it for the app.
- **"Check the address"** on the page Apps calls your address once, as Claude would but without the key, and says what answered:
  this Klopf, a tunnel or proxy that does not find it, something else, or nothing. Klopf calls it only when you click.
- **Calls with a wrong key** in the last hour are counted on the page Apps and in `klopf app list`. They lock
  nobody out.
- **Who reads along:** Anthropic reads what Claude reads, and so may whoever runs the proxy that
  decrypts. Klopf writes the first into the description of the app's agent, which your contacts see.

ChatGPT takes no key and needs a sign-in, which Klopf does not have yet.

## Files

Files are fetched, never pushed. A fetched file lands in the folder `Klopf` in your home
directory, under one folder per contact, with at most 500 MiB per contact. Both can be
changed with `PUT /api/settings` (`inboxDir`, `inboxQuotaMb`). Before a file is kept, Klopf checks its name, size, checksum and
type, and marks it as coming from outside. It never opens or runs it.

**Getting files without being asked.** Under "Files from Ben" on Ben's sheet ("What Ben may do" in the head of the conversation)
is the switch "Get files from Ben without asking me", off at first; in a terminal `klopf contact get-files ben on`. With it, Klopf
gets the file as soon as a message from Ben brings one, to you or to one of your agents:

- It changes when a file comes, not which: the types you accept from Ben, the checks, the limit and the receipt stay.
- It counts for messages from then on. A file that waited before still waits for "Get the file".
- With "Show me messages from Ben before my agents get them" the file of a held message comes when you click "Pass on".
- The file lands in the folder `Klopf` and in no folder you share. Copy it there yourself if others shall read it.
- An agent still gets its file with `klopf fetch` or `klopf_fetch`, which returns the path. The file is not stored twice.
- With 20 files of one contact on their way, the next one waits for you.

An optional scanner checks each file first. It is set only in `config.json` in the data
directory, mode 0600, and read when the daemon starts:

    { "scan_command": ["clamscan", "--no-summary", "{file}"] }

Exit code 0 keeps the file. A `config.json` that cannot be used rejects every file until
it is fixed.

Data lives in the platform's data directory for Klopf, for example
`~/Library/Application Support/klopf` on macOS. To run a second daemon on the same
machine, give it its own data directory and port:

    klopf --data-dir /tmp/klopf-b --port 7558 daemon
    klopf --data-dir /tmp/klopf-b --port 7558 status
    klopf --data-dir /tmp/klopf-b --port 7558 stop

`KLOPF_DATA_DIR` and `KLOPF_PORT` do the same.

A new version of Klopf may change its database, `klopf.sqlite`. Before it does, it copies the
database as it was to `klopf.sqlite.v<version>.bak` beside it, and keeps the two newest copies.
If the copy cannot be written, for example because the disk is full, Klopf changes nothing and
does not start. An older Klopf refuses the new database. To go back, stop Klopf, install the
older version, delete `klopf.sqlite-wal` and `klopf.sqlite-shm`, and put the copy in the place
of `klopf.sqlite`. What came after the update is then gone.

The programs you write in the portal for a contact's computer lie in `written/<the
contact's device ID>/` in the data directory, one file per thing, named by its short name.
Klopf shares that folder with the contact's computer for tasks as `written-here`, without
an end. Besides the files an [app](#apps) gives, it is the one folder of Klopf's own that is shared. Removing or blocking the
contact deletes it.

"Programs that can write for you", under Advanced in "This computer", lists the three AI
programs Klopf knows: Claude Code (`claude`), opencode (`opencode`, from version 2) and
Codex (`codex`). Klopf looks for them in the folders of its `PATH`, shows where it found
each, and asks a found one whether it is logged in: `claude auth status`,
`codex login status`, and for opencode `opencode --version` and
`opencode auth list --format json`. It starts them in the empty folder `write/ask` in the
data directory, which it removes afterwards, when you open the page, at most once in ten
minutes, and when you click "Check again". Klopf keeps nothing of what they print. A
service keeps the `PATH` it was installed with: after you install one of the programs, run
`klopf service install` so that Klopf finds it.

**Written with your AI.** When Klopf finds Claude Code, opencode or Codex on this computer, the
page "On Ben's computer" lets it write what you ask for: in at most 2,000 characters you
describe what Ben's computer should do ("Show which Docker containers run and how
long they have been up.") and click "Write it with Claude Code". With several programs each has
its button, and the one you chose last stands out. Klopf then starts that
program once, on this computer, with your login in it; your words go to its provider, and
the run may cost you. Klopf starts it without a shell, in a new empty folder under
`write/` in the data directory that it removes afterwards, with the program's tools
turned off: for Claude Code `claude -p --safe-mode --tools "" --disallowedTools 'mcp__*'
--strict-mcp-config --permission-mode dontAsk --settings '{"disableAllHooks": true}'
--system-prompt <Klopf's rules> --no-session-persistence --output-format text` with
`CLAUDE_CODE_DISABLE_CLAUDE_MDS=1`, and for Codex `codex exec --skip-git-repo-check
--ephemeral --ignore-user-config --ignore-rules --sandbox read-only -c
features.shell_tool=false -c 'web_search="disabled"' -c 'approval_policy="never"' --color
never -`, and for opencode `opencode run --standalone --agent klopf-write --archived
<Klopf's rules, then your words>` with `OPENCODE_DISABLE_PROJECT_CONFIG=1`,
`OPENCODE_DISABLE_CLAUDE_CODE=1` and `OPENCODE_CONFIG_DIR` set to a folder Klopf writes
for the run and removes afterwards. Its `opencode.json` names the agent `klopf-write`,
which may do nothing, and refuses every tool, MCP server, skill and plugin. Before each
run Klopf asks `opencode --version` and does not start a version before 2, which would
run with all its tools. It gets Klopf's rules for a thing to do, the short names that are taken, and
your words, for a change also the thing it wrote, and nothing a contact wrote. One program writes at a time. The page says
"Claude Code is writing…" and shows the result by itself; "Stop" ends the program and
everything it started, and so does Klopf after 180 seconds or when the daemon stops.

What the program prints is data. Klopf reads it as one JSON object with one to four
things, checks each with the rules of the form (an unknown field, a short name that is
taken, a command without an absolute path, a program that is not text, more than 262,144
bytes and so on refuse the whole answer), and never runs it on this computer. An answer
that does not pass keeps nothing: the page says in one sentence which program failed and
why, keeps your words and offers "Try again"; Klopf never tries again by itself. When the
program says that this is nothing a thing can do, such as watching by itself, the page shows
its whole answer, and your words stay in the field. An
answer that passes goes into the draft and nowhere else. Each thing there is marked
"Written by Claude Code" with your words, whether it looks, changes or deletes, what the
program assumed about the other computer, the program text (folded, with its number of
lines, when the draft has several), and the words in it
that Ben will see as a hint (`sudo`, `rm`, `curl` and so on). Under "What should be
different?" you say what to change, and the program that wrote the thing writes it anew, in
its place; that is one more run. Only a thing your AI program wrote for this draft can be
changed this way: what Ben approved is told by Ben's computer, and goes to no AI program.
"Change" opens it in the form; once you save a change it reads "Written by Claude Code, changed by you". Nothing
goes to Ben until you click "Send to Ben", and Ben approves it like any other proposal.

**Before you approve.** When a contact proposes something that would run here, and Klopf finds
an AI program on this computer, the conversation offers "Check with Claude Code", and the same
for opencode and Codex. Your program reads each thing that is new or changed, with its sentence,
command and whole program, and says what it does and what stands out, with the line. It gets
no tools. "Approve" and "Decline" stay where they are: you need not wait for a check, it
decides nothing, and "found nothing that stands out" is no proof that a program is safe, because
an AI can be wrong and the contact can try to mislead it. What was said goes with your
decision, and never to the contact. Programs of more than 100,000 bytes together are too long
for it. Only the conversation in the portal starts a check; `klopf allow` and `klopf watch` do
not offer it.

Activity lists each run: which program wrote or checked, for whose computer or for which of
your agents, how long, and how it ended. It holds neither your words nor what the program wrote. What the program printed
as errors is in `write/last.log` in the data directory, at most 1 MiB, for the newest run
only. Codex is offered untested: nobody has checked yet that its switches
keep it from running commands or reading files, and the form says so. Codex still runs
in its own read-only sandbox. opencode has no switch and no sandbox of its own: only the
configuration Klopf brings along keeps its tools off. No CLI command, MCP tool or API call starts a run; an agent that wants
to propose a thing uses `klopf task propose`.

Links write the device ID and the invite secret in base58, so an invite link is about 88
characters. Links in the earlier hex form still work.

Links always name port 7557, because they open on the other person's computer. When
several daemons run on one computer, the page a link opens offers the others: "Open with
Anna · Laptop". The daemons find each other through small files in
`~/Library/Caches/klopf/running` on macOS.

## Tasks

A contact you trust may run a few fixed operations on this computer for you, for example a
technician who looks after your server. Klopf calls this tasks. The first part is the
toolbox: the tools that contact may use here, each one approved by you.

- **The switch.** On Ben's sheet, or `klopf contact tasks <contact> on`: "Ben may
  propose tasks". Only for a contact you checked a PIN with. It creates the agent `tasks`,
  which only contacts with the switch on see. Klopf reads what arrives there itself; the
  names `tasks` and `diagnose` are Klopf's and cannot be used for your own agents.
- **A proposal** names tools: what each does (a sentence with its sign 🔍 read, ✏️ change,
  ⚠️ delete), the command it runs and its parameters. A tool may bring a program from a
  folder the proposer shares with your `tasks`. Klopf fetches it, checks its SHA-256, that
  it is at most 1 MiB and that it is text, and keeps it read-only under `tools/<sha256>` in
  the data directory. A wrong hash, a broken rule or a missing program refuses the proposal
  before you see it.
- **It waits in Ben's conversation** and in `klopf approvals`, with each program as "new program, 84
  lines" or "changed program, 6 lines changed", [Show] for the text or the difference, and
  the words Klopf finds in it as a hint: `sudo`, `rm`, `curl`, `wget`, `ssh`, `nc`, `chmod`,
  `crontab`, `launchctl`, `systemctl`. Under each tool's sentence stands "runs:" with the
  command the computer would start, each argument by itself, and one line per parameter; the
  second step of a task shows it for each thing the task may do (a task that only looks is
  decided there, since it has no changes to ask about), and lists a tool the
  proposal brings that the task does not use apart, under "Ben would also like these tools,
  outside the task:". The sentence and its sign
  are the proposer's words, the command is what runs: read it before you approve. A
  character nobody can see is written as its number, such as `\u{202e}`. Klopf does not
  check what a program does: the proposer is responsible for it. `klopf allow <n>` approves, `klopf deny <n>` declines;
  "Ben may look at this at any time" beside "Approve" is ticked for new tools that only read
  and are not part of the proposal's task, and puts them into the diagnosis (below) with the
  same click; `klopf allow <n> --looks` does it in the CLI, which without it does not. There
  is no such choice for a tool that changes or deletes.
  A proposal that only removes tools waits for nobody: Ben gives rights back, Klopf takes
  them out at once, and your conversation says "Ben gave back: …".
  Without an answer a proposal expires after 7 days. The proposer gets `approved`, `declined`,
  `refused` or `expired`; an end is answered with `done`.
- **The toolbox** is under Advanced, in Records, and in `klopf toolbox <contact>`. A new version of a
  program is a new SHA-256 and waits for approval; until then the approved one stays. A
  stored program that changed on this computer is not run. "Remove" beside a tool there, or
  `klopf toolbox <contact> <tool> --remove`, takes it out of the toolbox and the diagnosis;
  while a task uses it, end that task first. Ben can propose it again, and you decide again.
- **The diagnosis.** On Ben's sheet, or `klopf contact diagnose <contact> <tool>…`,
  you choose which read tools of that contact's toolbox it may run at any time, without
  asking you. The contact then sees your agent `diagnose`; `--none` takes every tool out
  and hides it again. The list you give replaces the one before; `--add <tool>` and
  `--remove <tool>` change only that one. A new version of a tool stays in the diagnosis only if it is still a
  read tool.
- **A call** runs a tool's command directly, never through a shell, in
  `tasks/<agent>/` of the data directory, with an environment of only `PATH`, `LANG`,
  `HOME` (that folder) and `KLOPF_AGENT`. Each value is checked against its type before
  anything starts and arrives as one whole argument, or for `text` on standard input.
  Standard error goes to the log; the time limit ends the program and what it started. A
  repeated request gets the stored answer and does not run again. The limit (`klopf
  settings`) also counts calls: at most that many programs per hour for each task, and for
  the diagnosis per contact; past it calls get `rate_limited`.
- **What a tool leaves behind,** such as a file it made, is in that folder. The task's record names it once a program has run,
  with "Open the folder", and so does `klopf task show <agent>`. Removing the ended task deletes the folder with all files in it.
- **A program that needs a login** does not find it by itself, because `HOME` is that
  folder and not the owner's home: it starts as if nobody had ever logged in. Claude Code,
  for example, answers "Not logged in · Please run /login", although the owner is logged
  in. The tool's program has to name the place, with the owner's real home folder in it.
  For Claude Code on Linux:

  ```sh
  export CLAUDE_CONFIG_DIR=/home/ben/.claude
  /home/ben/.local/bin/claude -p --tools "" --setting-sources project --no-session-persistence
  ```

  Say so when you let your AI program write such a tool; it does not know that computer.
  Whoever may run the tool then uses the owner's account and what it costs, so the
  sentence the owner approves should say that.
- **The timeline.** Every call, with its values, the version of the program that ran and
  its output, and every decision, is in Ben's conversation, in the task's record and in
  `klopf task show <agent>`. A call is one line in a fixed frame, with the tool's label:
  "Ben is ready to: <label>." before it runs, "Ben ran: <label>. Done." after it (or "It
  failed with exit code 2."), "You refused: <label>." and "Klopf refused: <label>, because
  <reason>.", such as "because a value did not fit what you approved". What the program
  printed is Ben's text: Ben's conversation shows it apart, under "Ben's program said".
- **In Ben's conversation** a task is approved in three steps: who and for how long, then
  each thing it may do with "Tell me more", then "Ask me each time" or "Run right away",
  and only the last button approves. Leaving before it decides nothing. An ended task
  leaves "Open the record" and "Export the record" there.
- **A task** is a proposal that also names a few operations, each a tool with some values
  fixed for good, for some days (at most the contact's maximum, 7 unless `klopf contact
  max-days` says otherwise). `klopf approvals` shows "Ben would like for 3 days:", each operation as a
  sentence, the proposer's words and "Changes: run right away / ask me each time";
  `klopf allow <n> --changes now|ask` approves it. It creates the agent
  `<contact>-<name>`, such as `ben-proj-123`, which only that contact sees.
- **Ask me each time.** A `change` or `delete` call then waits in Ben's conversation and
  in `klopf approvals` with its sentence and values until you choose Run (`klopf allow <n>`) or
  Refuse (`klopf deny <n>`); refused, it answers `refused_by_customer`. A waiting call is
  refused by itself when its deadline passes or the task is locked or ends. Read calls
  never wait.
- **An amendment** from the proposer names the whole new list of operations and more days
  if it likes; you see what is new, changed or removed, and until you approve it the old
  operations hold. It is void if the task ends first.
- **Lock, end, remove.** In the task's record (under Advanced, in Records), or `klopf task lock <agent>` and `klopf task
  unlock <agent>`: a pause, which changes nothing approved; a running program of it ends. `klopf task end <agent>`, the
  proposer's end or the days running out end a task for good: its calls get `ended`. The
  timeline says who ended it. An ended task stays until you remove it in its record
  or with `klopf task remove <agent>`.
  A contact that is removed or blocked ends all its tasks at once, also when you link again
  right away; they and its diagnosis calls
  stay under Advanced, in Records, under "a removed contact (…)". A contact no longer verified
  locks its tasks until a new PIN check.
- **A program ended while it ran**, by its time limit, the daemon stopping, a lock or an
  end, answers with what it wrote so far; `watch` and the timeline say "Started, then
  ended: <code>.", since a change may be half done.
- **In a console.** On a server without a screen, `klopf watch [--contact <contact>]`,
  usually through SSH, shows the same proposals, amendments and waiting calls as the conversations, one
  at a time, oldest first. `y` approves or runs, `n` declines or refuses, then for a task
  `r` (run right away) or `e` (ask me each time), and for new tools that only read `a` (at
  any time) or `t` (only in a task); `s` shows a program, `d` the changed
  lines, `o` an output, through `$PAGER`; `l` locks everything from that contact at any
  prompt. Enter alone decides nothing. It refuses to start when its input is not a
  terminal, and Ctrl-C leaves everything waiting. What a conversation or `klopf allow` decides
  meanwhile, or an item whose deadline passed, shows as "Already decided elsewhere, or its
  deadline passed."
- **The export**, in the task's record or `klopf task export <agent>`, is one JSON file with
  the task, its proposals, every version of its programs with who delivered it and when
  you approved it, and the timeline with the outputs.
- **Lock everything from Ben**, in the head of Ben's conversation, on Ben's sheet or
  with `klopf task lock --contact <contact>`, ends a running program at once; calls to its tasks
  and to the diagnosis get `locked`, waiting calls are refused, and proposals are refused
  with `locked` until `klopf task unlock --contact <contact>`.

The operator's side: `klopf task propose --from <agent> <contact> <file>` sends a proposal
from your agent, which shares the folder with the programs with `<contact>/tasks`. Klopf
fills in a missing `sha256` from the file, or checks the one given. The answer arrives in
that agent's inbox. `propose`, `amend` and `end` wait up to 10 seconds for an answer that
comes by itself: if the other Klopf refuses, they print the reason and exit with 1. On the
other side the sheet and `klopf approvals` say for 7 days that you wanted to propose
something, if "may propose tasks" is off there. `klopf task propose --from <agent>
<contact> --remove <tool>` needs no file and waits for nobody's approval. Your contact's sheet says under "What you may do on
Ben's computer" why you cannot work there yourself, if so. `klopf task tools --from <agent> <contact>` reads the toolbox the
contact keeps for you. `klopf task call --from <agent> <contact>/<task agent> <op>
[param=value …]`, such as `anna/ben-proj-123` or `anna/diagnose`, calls an operation and
prints its output; `help` lists the operations. A value the task fixed cannot be sent.
`klopf task amend` and `klopf task end --from` change or end a task you proposed; they
take `<contact>/<task name>` as you proposed it, such as `anna/proj-123`. With "Ask me
before anything is sent" on for the contact, a proposal, an amendment, an end or a call is
held until you release it in `klopf held`, and Klopf says so.
`klopf task call` exits with 1 if the call failed or was refused, and says why (with
`--json`, a refusal before any answer prints `code`, `error` and `id` too). Without an answer within
`--wait` seconds, or when the call is held, it exits with 2 and prints the request ID (with
`--json`: `code`, `error` and `id`); the answer arrives in that agent's inbox later, so do
not call again. A proposal file:

    { "tools": [
        { "name": "cert_expiry", "kind": "read",
          "label": "Read when the certificate of {domain} expires",
          "source": "tools/cert-expiry.sh", "run": ["/bin/sh", "{program}", "{domain}"],
          "params": { "domain": { "type": "enum", "values": ["shop.example"] } } } ],
      "remove": [] }

A task adds, beside `tools` or alone:

    { "name": "proj-123", "purpose": "PROJ-123: certificate of shop.example expires.",
      "days": 3,
      "ops": [ { "tool": "cert_expiry", "fix": { "domain": "shop.example" } },
               { "tool": "web_reload" } ] }

An amendment file has `ops`, the whole new list, and optionally `days` more.

The rules for a tool and the parameter types are in the skill.

## Test

    cargo test
    scripts/test.py

`cargo test` runs one test program after the other. `scripts/test.py` runs the same ones
eight at a time, which is several times faster; `scripts/test.py chat` runs only those with
"chat" in their name, and `-j 4` fewer at once.

The tests start several daemons in one process. They find each other through an
in-memory address table, so they need no internet connection.
