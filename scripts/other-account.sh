#!/bin/sh
# Starts a daemon of its own and asks it as this account and as `nobody`: the first is
# served, the second gets 403. Needs sudo without a password, as on the runners of CI.
#
# Usage: scripts/other-account.sh [klopf] [port]
set -eu

klopf=${1:-target/debug/klopf}
port=${2:-7581}
dir=$(mktemp -d)
HOME=$dir "$klopf" --data-dir "$dir/data" --port "$port" daemon --foreground 2>"$dir/log" &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; rm -rf "$dir"' EXIT

# 000 stands for no answer.
ask() { "$@" curl -s -o /dev/null -w '%{http_code}' "http://$host:$port$path" || true; }

host=127.0.0.1 path=/
for _ in $(seq 60); do
    [ "$(ask env)" != 000 ] && break
    sleep 0.5
done

failed=0
for host in 127.0.0.1 localhost; do
    for path in / /static/app.css /api/status; do
        mine=$(ask env)
        theirs=$(ask sudo -n -u nobody)
        echo "http://$host:$port$path: this account $mine, nobody $theirs"
        case $mine in 403 | 000) failed=1 ;; esac
        [ "$theirs" = 403 ] || failed=1
    done
done
if "$klopf" --data-dir "$dir/data" --port "$port" status | grep "Other accounts"; then
    failed=1
fi
[ "$failed" = 0 ] || { cat "$dir/log" >&2; exit 1; }
