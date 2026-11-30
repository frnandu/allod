#!/usr/bin/env bash
# resolve_announce: no addresses are announced without an alias (ldk-node would not start).
# The single-quoted scripts run in a fresh shell, which expands them.
# shellcheck disable=SC2016
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
fail() { echo "FAIL: $*" >&2; exit 1; }
# "alias|announce", in a fresh set -e shell like the entrypoint's.
run() {
  LDK_ALIAS=$1 ANNOUNCE=$2 bash -euo pipefail -c \
    'log() { echo "$*" >&2; }; source "$1"; resolve_announce; echo "$ALIAS|$ANNOUNCE"' _ "$here/ldk-announce.sh" 2>/dev/null
}
onion="pg6mmjiyjmcrsslvykfwnntlaru7p5svn6y2ymmju6nubxndf4pscryd.onion:9735"

[ "$(run "" "$onion")" = "|" ] || fail "no alias, onion: $(run "" "$onion")"
[ "$(run "  " "$onion,203.0.113.10:9735")" = "|" ] || fail "blank alias"
[ "$(run alice "$onion")" = "alice|$onion" ] || fail "alias and onion"
[ "$(run " my node " "$onion")" = "my node|$onion" ] || fail "alias is trimmed"
[ "$(run alice "")" = "alice|" ] || fail "alias, private"
[ "$(run "" "")" = "|" ] || fail "no alias, private"
# LDK_ALIAS not set at all.
out=$(env -u LDK_ALIAS ANNOUNCE="$onion" bash -euo pipefail -c \
  'log() { :; }; source "$1"; resolve_announce; echo "$ALIAS|$ANNOUNCE"' _ "$here/ldk-announce.sh") || fail "unset alias stops a set -e shell"
[ "$out" = "|" ] || fail "unset alias: $out"
# The owner is told why, and what to set.
msg=$(ANNOUNCE="$onion" bash -euo pipefail -c \
  'log() { echo "$*" >&2; }; source "$1"; resolve_announce' _ "$here/ldk-announce.sh" 2>&1)
[[ "$msg" == *"$onion"*ALLOD_ALIAS* ]] || fail "message: $msg"
echo "PASS: no announced addresses without an alias"
