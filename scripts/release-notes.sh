#!/bin/sh
# Prints the text of the newest section of CHANGELOG.md, without its heading: the text of
# the GitHub release.
#
# Usage: scripts/release-notes.sh [CHANGELOG.md]
set -eu
awk '/^## / { if (seen) exit; seen = 1; next } seen' "${1:-CHANGELOG.md}"
