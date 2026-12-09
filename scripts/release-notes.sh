#!/usr/bin/env bash
# Release notes of an Allod server release, from CHANGELOG.md: one place for the Nostr
# release (scripts/publish-nostr.sh), the GitHub release (release.yml) and umbrelOS
# (allod/umbrel-app.yml releaseNotes, checked in CI).
#
# Usage: scripts/release-notes.sh <version> [--ref REF]
#          prints the "## <version>" section of CHANGELOG.md at REF (default v<version>,
#          or HEAD when there is no such tag yet). A REF without that section (a tag made
#          before the section was written) falls back to the working tree's CHANGELOG.md,
#          then to the commit titles since the previous stable tag, with a warning.
#        scripts/release-notes.sh <version> --draft [--ref REF]
#          prints only that commit list, as bullets to edit (`just release-notes`).
#        scripts/release-notes.sh --check-umbrel
#          fails unless allod/umbrel-app.yml's version has a CHANGELOG.md section whose
#          bullets are its releaseNotes.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
die() { echo "release-notes: $*" >&2; exit 1; }

# The "## <version>" section of a changelog on stdin, without blank lines around it.
section() {
  awk -v v="## $1" '$0 == v {on=1; next} on && /^## / {exit} on {print}' \
    | sed -e '/./,$!d' | tac | sed -e '/./,$!d' | tac
}

# One line per bullet: wrapped lines joined, blank lines dropped.
bullets() {
  awk '{sub(/^[[:space:]]+/, ""); sub(/[[:space:]]+$/, "")}
       /^- / {if (b != "") print b; b=$0; next}
       $0 == "" {next}
       {b = b " " $0}
       END {if (b != "") print b}'
}

# Commit titles since the stable tag before REF, minus merges and version bumps.
draft() {
  local commit=$1 prev range
  prev=$(git describe --tags --abbrev=0 --match 'v[0-9]*' --exclude '*-*' "$commit^" 2>/dev/null || true)
  range=${prev:+$prev..}$commit
  git log --no-merges --format='- %s' "$range" \
    | grep -viE '^- (umbrel( version)? [0-9.]+|release [0-9.]+|v?[0-9]+\.[0-9]+\.[0-9]+)$' || true
}

if [ "${1:-}" = --check-umbrel ]; then
  manifest=allod/umbrel-app.yml
  version=$(sed -n 's/^version: *"\{0,1\}\([^"]*\)"\{0,1\} *$/\1/p' "$manifest")
  [ -n "$version" ] || die "no version in $manifest"
  want=$(section "$version" <CHANGELOG.md | bullets)
  [ -n "$want" ] || die "CHANGELOG.md has no \"## $version\" section ($manifest is at $version)"
  # releaseNotes: >- … up to the next top-level key; bullets are paragraphs.
  have=$(awk '/^releaseNotes:/ {on=1; next} on && /^[^[:space:]]/ {exit} on {print}' "$manifest" | bullets)
  if [ "$want" != "$have" ]; then
    echo "release-notes: $manifest releaseNotes differ from CHANGELOG.md \"## $version\":" >&2
    diff <(echo "$want") <(echo "$have") >&2 || true
    exit 1
  fi
  echo "umbrel releaseNotes match CHANGELOG.md $version"
  exit 0
fi

version=${1:?usage: $0 <version> [--ref REF] [--draft] | --check-umbrel}
version=${version#v}
shift
ref='' mode=notes
while [ $# -gt 0 ]; do
  case $1 in
    --ref) ref=${2:?--ref needs a value}; shift 2 ;;
    --draft) mode=draft; shift ;;
    *) die "unknown option: $1" ;;
  esac
done
if [ -z "$ref" ]; then
  ref=HEAD
  git rev-parse -q --verify "refs/tags/v$version" >/dev/null && ref=v$version
fi
commit=$(git rev-parse --verify -q "$ref^{commit}") || die "unknown git ref $ref"

if [ "$mode" = draft ]; then
  draft "$commit"
  exit 0
fi

notes=$(git show "$commit:CHANGELOG.md" 2>/dev/null | section "$version" || true)
if [ -z "$notes" ] && [ -f CHANGELOG.md ]; then
  notes=$(section "$version" <CHANGELOG.md)
  [ -n "$notes" ] && echo "release-notes: \"## $version\" is not in CHANGELOG.md at $ref; using the working tree's" >&2
fi
if [ -z "$notes" ]; then
  echo "release-notes: no \"## $version\" in CHANGELOG.md; listing the commits instead" >&2
  notes=$(draft "$commit")
fi
[ -n "$notes" ] || die "nothing to say about $version"
printf '%s\n' "$notes"
