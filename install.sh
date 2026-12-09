#!/bin/sh
# Installs Klopf from a GitHub release into ~/.local/bin. macOS and Linux, no Rust, no sudo.
#
#   curl -fsSL https://raw.githubusercontent.com/deemkeen/klopf/main/install.sh | sh
#
# KLOPF_VERSION=v0.2.0 picks a version; the default is the newest release. Running it again
# updates Klopf and restarts the service when one is installed.
set -eu

REPO=deemkeen/klopf
VERSION=${KLOPF_VERSION:-}
# For tests: where the release files are, instead of GitHub.
BASE=${KLOPF_DOWNLOAD_URL:-https://github.com/$REPO/releases/download}
BIN_DIR=$HOME/.local/bin

fail() {
    echo "install.sh: $*" >&2
    exit 1
}

need() {
    command -v "$1" >/dev/null 2>&1 || fail "this needs $1."
}

need curl
need tar
need uname

case $(uname -s) in
Darwin) os=apple-darwin ;;
Linux) os=unknown-linux-musl ;;
*) fail "Klopf runs on macOS and Linux. This is $(uname -s)." ;;
esac
case $(uname -m) in
arm64 | aarch64) cpu=aarch64 ;;
x86_64 | amd64) cpu=x86_64 ;;
*) fail "Klopf is built for arm64 and x86_64. This is $(uname -m)." ;;
esac
target=$cpu-$os

if [ "$(id -u)" = 0 ]; then
    fail "run it as your own user, without sudo. Klopf goes into ~/.local/bin."
fi

if [ -z "$VERSION" ]; then
    # The newest release that is not a pre-release.
    VERSION=$(curl -fsSL "https://api.github.com/repos/$REPO/releases/latest" |
        sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' | head -n 1)
    [ -n "$VERSION" ] || fail "could not find the newest release of $REPO."
fi
case $VERSION in
v*) ;;
*) VERSION=v$VERSION ;;
esac

if command -v sha256sum >/dev/null 2>&1; then
    sum() { sha256sum "$1" | cut -d ' ' -f 1; }
elif command -v shasum >/dev/null 2>&1; then
    sum() { shasum -a 256 "$1" | cut -d ' ' -f 1; }
else
    fail "this needs sha256sum or shasum to check the download."
fi

name=klopf-$VERSION-$target
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM

echo "Loading Klopf $VERSION for $target"
curl -fsSL -o "$tmp/$name.tar.gz" "$BASE/$VERSION/$name.tar.gz" ||
    fail "could not load $BASE/$VERSION/$name.tar.gz"
curl -fsSL -o "$tmp/SHA256SUMS" "$BASE/$VERSION/SHA256SUMS" ||
    fail "could not load the checksums of $VERSION."

expected=$(awk -v f="$name.tar.gz" '$2 == f || $2 == "*" f { print $1 }' "$tmp/SHA256SUMS")
actual=$(sum "$tmp/$name.tar.gz")
if [ -z "$expected" ] || [ "$expected" != "$actual" ]; then
    fail "the checksum of $name.tar.gz does not match SHA256SUMS. Nothing was installed."
fi

tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
[ -f "$tmp/$name/klopf" ] || fail "the archive has no klopf in it. Nothing was installed."

mkdir -p "$BIN_DIR"
# A new file next to the old one, then one rename: a running klopf keeps its old file.
cp "$tmp/$name/klopf" "$BIN_DIR/.klopf.new"
chmod 755 "$BIN_DIR/.klopf.new"
mv -f "$BIN_DIR/.klopf.new" "$BIN_DIR/klopf"
echo "Installed $BIN_DIR/klopf ($VERSION)"

# An update: the service runs the old version until it is started again.
if [ -f "$HOME/Library/LaunchAgents/klopf.daemon.plist" ] ||
    [ -f "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/klopf.service" ]; then
    "$BIN_DIR/klopf" service restart || echo "Restart the service with: klopf service restart" >&2
fi

case ":$PATH:" in
*":$BIN_DIR:"*) ;;
*)
    echo
    echo "$BIN_DIR is not on your PATH. Add it, for example in ~/.zshrc or ~/.bashrc:"
    echo "  export PATH=\"\$HOME/.local/bin:\$PATH\""
    echo "Until then, run $BIN_DIR/klopf."
    ;;
esac

echo
echo "Next: klopf setup"
