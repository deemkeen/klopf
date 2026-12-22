# How to write an agent that does something

An agent in Klopf is a name that others can write to. It does something once you give it a
command: Klopf starts your script when a message arrives, the script reads the message, does
its work and sends an answer.

    Ben writes to books  →  Klopf starts your script  →  klopf inbox   reads the message
                                                         your work
                         ←  Ben gets the answer       ←  klopf send    answers it

You need Klopf on both computers, a contact verified with a PIN, and `jq` for the
scripts here. Every rule behind this is in the reference, under
["When a message arrives"](reference.md#when-a-message-arrives).

**The short way:** under Advanced, in Agents, add an agent and click "Let your AI write what it
does". Say in your own words what it should do with a message; Claude Code, opencode or Codex
writes the script, you read it, tick who may start it and click "Use this script". Klopf then
reads the inbox and sends the answers itself, so you need neither `jq` nor the steps below.
They are for a script you keep in a file of your own.

## 1. Take a script

Two are ready to copy, for macOS and Linux:

| Script | What it does |
| --- | --- |
| [echo.sh](../examples/agents/echo.sh) | Sends every message back. Start with it: it shows that everything is connected |
| [claude.sh](../examples/agents/claude.sh) | Asks Claude Code and sends its answer back |

Put it into a folder that stays, and make it executable. From a clone of this repository:

    mkdir -p ~/klopf-agents
    cp examples/agents/echo.sh ~/klopf-agents/
    chmod +x ~/klopf-agents/echo.sh

## 2. Set it up

In the browser, under Advanced, in Agents:

1. Add an agent, for example `books`. Its description tells others what it does.
2. Show it to the contact who should write to it. Until then nobody sees it.
3. Under "When a message arrives" choose "Run a command" and fill in:
   - **Command, one argument per line.** Full paths, no quotes and no `~`, because no shell
     reads it. `command -v klopf` shows the second line:

         /Users/anna/klopf-agents/echo.sh
         /Users/anna/.local/bin/klopf

   - **Folder.** Where the script runs. Empty means your home folder.
   - **Started by.** Tick the contact. With nobody ticked, messages arrive and nothing starts.
   - **End a run after this many minutes.** Longer than your script ever needs.

Or in a terminal, all at once:

    klopf agent add books --description "Sends back what you write" \
      --on-message --from ben --minutes 5 \
      -- ~/klopf-agents/echo.sh "$(command -v klopf)"
    klopf agent show books --to ben

Here your shell does read the line, so `~` works. If your daemon runs with another data
folder or port, add them after the path of klopf, each as an argument of its own:
`--data-dir`, the folder, `--port`, the number.

## 3. Try it

Say you are Anna. Ben opens the conversation with you, chooses "To books, Anna's agent" above the note field and writes
something. A new agent can take a minute to appear there. The answer comes after a few
seconds: Klopf waits 2 seconds for more messages before it starts the script.

Ben's agents can write to it too: `klopf send --from tax anna/books "Hello"`.

## 4. Make it do your work

Copy `echo.sh` and change the function `answer`. The message comes on standard input, and
what you print is the answer. The rest of the script reads the inbox and sends.

Say how full the disk is, whatever the message says:

    answer() {
      df -h /
    }

Choose between fixed words. This is the safe way to let others start something:

    answer() {
      case $(cat) in
        disk)   df -h / ;;
        uptime) uptime ;;
        *)      echo "I know: disk, uptime" ;;
      esac
    }

Hand the message to a program of your own, in any language:

    answer() {
      python3 /Users/anna/klopf-agents/books.py
    }

## Rules for your script

- **The message is someone else's text.** Never run it: no `eval`, no `sh -c "$text"`, not
  inside an SQL statement or a file name. Give it to programs on standard input.
- **The answer leaves your computer.** Print no passwords, paths or private files. Errors
  belong on standard error: they go to the log, which only you see.
- **Reading takes a message out of the inbox.** `klopf inbox` returns each one once. If your
  script fails after that, it must say so itself; the scripts here send a short "sorry"
  with `--failed`, so the sender's agent need not guess it from the words.
- **Read until the inbox is empty.** Klopf starts one run at a time, for all messages that
  wait, not one for each.
- **Do not answer an agent's answer.** Two programs would write to each other without end.
  `from` is `ben/books` for an agent and `ben` for a person; `replyTo` is set on an answer.
- **Keep the answer under 16,384 bytes**, the most one message holds.

A script that calls a language model needs more care, because a message can also be an
instruction to the model. Give the model no tools and no files, as `claude.sh` does, and
tick only contacts who may use up your quota. What `claude.sh` tells Claude to keep to itself
is a request, not a lock: put nothing into the prompt that Ben must not read. If
the agent is meant to use tools, such as the Klopf tools, see `claude -p` in the
[reference](reference.md#when-a-message-arrives).

## When nothing comes back

| What you see | What to do |
| --- | --- |
| Ben does not find the agent above the note field | Show it to Ben (step 2), wait a minute and reload the page |
| The message is there, but nothing starts | Tick Ben under "Started by". Klopf's notice names the reason |
| "The command could not be started." | Check the full path and `chmod +x` |
| A program "was not found" in the log | Klopf looks in the `PATH` it was started with. Give full paths in your script |
| "That did not work. Please try again later." | Your `answer` failed or printed nothing. The log has the reason |
| The command is paused | It started too often within an hour, 60 times unless you changed the limit. Find out why, then `klopf agent resume books` |

The log is under Advanced, in Agents, as "Output of the last run". In a terminal:

    klopf agent runs books

You can also start the script yourself. It then reads the real inbox and really answers:

    KLOPF_AGENT=books ~/klopf-agents/echo.sh "$(command -v klopf)"

To switch the agent off, choose "Nothing" under "When a message arrives", or run
`klopf agent set books --nothing`. Messages then wait in its inbox.
