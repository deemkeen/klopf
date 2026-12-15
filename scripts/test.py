#!/usr/bin/env python3
"""Runs the tests as `cargo test` does, but several test programs at a time.

    scripts/test.py              all of them
    scripts/test.py chat work    only programs with "chat" or "work" in their name
    scripts/test.py lib          the tests inside src/
    scripts/test.py -j 4         four at a time instead of eight

Prints the output of the programs that failed, and ends with 1 if one did.
Needs Python 3.9 or newer and nothing else.
"""

import argparse
import json
import os
import re
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# The ones that take longest start first, so that none of them is left over at the end.
SLOW = ["messages", "linking", "portal", "daemon_cli", "task_flow", "agents", "agent_access", "runs", "watch"]


def build(names):
    """Builds the test programs with one of `names` in their name, or all: names and paths."""
    cmd = ["cargo", "test", "--locked", "--no-run", "--message-format=json-render-diagnostics"]
    if names:
        files = sorted(f.stem for f in (ROOT / "tests").glob("*.rs") if any(n in f.stem for n in names))
        only = [a for f in files for a in ("--test", f)] + (["--lib"] if "lib" in names else [])
        if not only:
            sys.exit("No test program has such a name.")
        cmd += only
    out = subprocess.run(cmd, cwd=ROOT, stdout=subprocess.PIPE, text=True)
    if out.returncode:
        sys.exit(out.returncode)
    found = []
    for line in out.stdout.splitlines():
        m = json.loads(line) if line.startswith("{") else {}
        if m.get("executable") and m.get("profile", {}).get("test"):
            kind = m["target"]["kind"][0]
            name = m["target"]["name"]
            found.append((name if kind == "test" else f"{name} ({kind})", m["executable"]))
    return sorted(found, key=lambda t: SLOW.index(t[0]) if t[0] in SLOW else len(SLOW))


def run(test):
    name, path = test
    env = {**os.environ, "CARGO_MANIFEST_DIR": str(ROOT)}
    r = subprocess.run([path], cwd=ROOT, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
    return name, r.returncode, r.stdout


def main():
    args = argparse.ArgumentParser(description="Runs the test programs several at a time.")
    args.add_argument("names", nargs="*", help="only programs with one of these words in their name")
    args.add_argument("-j", "--jobs", type=int, default=8, help="how many at a time (default: 8)")
    args = args.parse_args()

    start = time.time()
    tests = build(args.names)
    built = time.time()
    passed = failed = ignored = 0
    broken = []
    with ThreadPoolExecutor(max(args.jobs, 1)) as pool:
        for name, code, out in pool.map(run, tests):
            for m in re.finditer(r"^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored", out, re.M):
                passed, failed, ignored = passed + int(m[1]), failed + int(m[2]), ignored + int(m[3])
            if code:
                broken.append(name)
                print(f"===== {name}\n{out}")
    print(
        f"{len(tests)} programs: {passed} passed, {failed} failed, {ignored} ignored. "
        f"Build {built - start:.0f} s, tests {time.time() - built:.0f} s."
    )
    if broken:
        sys.exit("Failed: " + ", ".join(broken))


if __name__ == "__main__":
    main()
