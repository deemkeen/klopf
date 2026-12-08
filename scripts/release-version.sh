#!/bin/sh
# Checks that a release tag, the version in Cargo.toml and the newest section of
# CHANGELOG.md name the same version. Prints `version=…` and `prerelease=true|false` for
# $GITHUB_OUTPUT; a tag with a suffix such as v0.2.0-rc.1 is a pre-release.
#
# Usage: scripts/release-version.sh <tag> [Cargo.toml] [CHANGELOG.md]
set -eu

tag=$1
cargo=${2:-Cargo.toml}
changelog=${3:-CHANGELOG.md}

case $tag in
v[0-9]*) ;;
*)
    echo "The tag $tag does not name a version such as v0.2.0." >&2
    exit 1
    ;;
esac
version=${tag#v}

# The first `version = "…"` is the one of [package], which comes first.
in_cargo=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$cargo" | head -n 1)
# The newest section: "## 0.2.0 - 2026-12-20" or "## [0.2.0] - 2026-12-20".
in_changelog=$(sed -n 's/^## \[\{0,1\}\([0-9][^] ]*\).*$/\1/p' "$changelog" | head -n 1)

if [ "$in_cargo" != "$version" ]; then
    echo "The tag says $version, Cargo.toml says ${in_cargo:-nothing}. Set the version in Cargo.toml and tag again." >&2
    exit 1
fi
if [ "$in_changelog" != "$version" ]; then
    echo "The tag says $version, the newest section of CHANGELOG.md is ${in_changelog:-missing}. Write its section and tag again." >&2
    exit 1
fi

case $version in
*-*) prerelease=true ;;
*) prerelease=false ;;
esac
echo "version=$version"
echo "prerelease=$prerelease"
