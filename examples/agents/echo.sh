#!/bin/sh
# An agent for Klopf that sends every message back as "Echo: …". docs/howto-agents.md says
# how to set it up. To make your own agent, copy this file and change only `answer`.
#
# Arguments: the full path of klopf, then --data-dir and --port if yours are not the default.
set -u
PATH="$PATH:/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin"

# Your part: the message comes on standard input, what you print is the answer. Anything
# for the log goes to standard error. Ending with an error sends `SORRY` instead.
answer() {
  printf 'Echo: '
  cat
}
SORRY="That did not work. Please try again later."

: "${KLOPF_AGENT:?Klopf sets KLOPF_AGENT. To try the script yourself, set it to the name of the agent}"
[ $# -gt 0 ] || { echo "The first argument must be the path of klopf." >&2; exit 2; }
command -v jq >/dev/null || { echo "jq was not found." >&2; exit 2; }

work=$(mktemp -d "${TMPDIR:-/tmp}/klopf-agent.XXXXXX") || exit 1
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM

failed=0
# One call gives at most 100 messages: read until there are none.
while :; do
  new=$("$@" inbox --agent "$KLOPF_AGENT") || exit 1
  [ -n "$new" ] || break
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | jq -r .id)
    from=$(printf '%s' "$line" | jq -r .from)
    reply_to=$(printf '%s' "$line" | jq -r '.replyTo // empty')
    # ben/books is an agent, ben is a person. No answer to an agent's answer: two programs
    # would write to each other without end.
    case $from in
      */*) [ -z "$reply_to" ] || { echo "$id from $from: an agent's answer, left alone"; continue; } ;;
    esac
    printf '%s' "$line" | jq -j .text >"$work/message"
    mark=
    if answer <"$work/message" >"$work/answer" && [ -s "$work/answer" ]; then
      # A message holds at most 16,384 bytes. iconv drops a character cut in half.
      text=$(head -c 16000 "$work/answer" | iconv -c -f UTF-8 -t UTF-8)
    else
      echo "$id from $from: no answer" >&2
      text=$SORRY
      mark=--failed
      failed=1
    fi
    if "$@" send --from "$KLOPF_AGENT" --reply-to "$id" $mark -- "$from" "$text" </dev/null; then
      echo "$id from $from: answered"
    else
      echo "$id from $from: the answer was not sent" >&2
      failed=1
    fi
  done <<LINES
$new
LINES
done
exit $failed
