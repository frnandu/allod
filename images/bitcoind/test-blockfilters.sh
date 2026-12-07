#!/usr/bin/env bash
# The opt-in block filter helper: what it reports and when it restarts bitcoind.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/control" "$tmp/data"
export BLOCKFILTERS_LIB=1 BLOCKFILTERS_CTRL="$tmp/control" BLOCKFILTERS_DATA="$tmp/data" \
  BLOCKFILTERS_LIBDIR="$here" BLOCKFILTERS_CHAIN=main BLOCKFILTERS_PRUNE=10000
# shellcheck source=blockfilters.sh
source "$here/blockfilters.sh"
set +u
fail() { echo "FAIL: $*"; exit 1; }
STOPS=0
INDEXINFO=""
cli() {
  case $1 in
    stop) STOPS=$((STOPS + 1)) ;;
    getindexinfo) [ -n "$INDEXINFO" ] && printf '%s\n' "$INDEXINFO" ;;
  esac
}
field() { python3 -c 'import json,sys; v=json.load(open(sys.argv[1]))[sys.argv[2]]; print(json.dumps(v))' "$ST" "$1"; }

[ "$(bf_state)" = available ] || fail "fresh pruned node: $(bf_state)"
report
[ "$(field state)" = '"available"' ] || fail "report state"
[ "$(field estimate_bytes)" = $((12000 * 1024 * 1024)) ] || fail "mainnet estimate"
[ "$(field reserve_mib)" = 24000 ] || fail "reserve from prune-size.sh"
[ "$(field requested)" = false ] || fail "not requested"
maybe_restart; [ "$STOPS" = 0 ] || fail "no restart without a request"

echo '{"keep":true}' >"$REQ"
[ "$(bf_state)" = restarting ] || fail "requested: $(bf_state)"
echo '{"state":"loading","updated_at":1}' >"$FASTSYNC_ST"
maybe_restart; [ "$STOPS" = 0 ] || fail "never cut off a snapshot load"
echo '{"state":"downloading","updated_at":1}' >"$FASTSYNC_ST"
maybe_restart; [ "$STOPS" = 1 ] || fail "restart while the snapshot downloads"
maybe_restart; [ "$STOPS" = 1 ] || fail "restart only once"
[ "$(bf_state)" = failed ] || fail "a restart that did not turn it on: $(bf_state)"

ACTIVE=1
INDEXINFO='{ "basic block filter index": { "synced": false, "best_block_height": 1234 } }'
report
[ "$(field state)" = '"active"' ] || fail "active"
[ "$(field index_height)" = 1234 ] || fail "index height"
[ "$(field index_synced)" = false ] || fail "index synced"
ACTIVE=0

rm "$REQ"; maybe_restart; [ ! -f "$RESTARTED" ] || fail "canceled request clears the marker"
mkdir -p "$tmp/data/blocks"; touch "$tmp/data/blocks/blk00007.dat"
[ "$(bf_state)" = too_late ] || fail "genesis pruned: $(bf_state)"
echo '{"keep":true}' >"$REQ"
[ "$(bf_state)" = too_late ] || fail "requested too late: $(bf_state)"
maybe_restart; [ "$STOPS" = 1 ] || fail "no restart when it cannot help"
PRUNE_MIB=0; [ "$(bf_state)" = after_sync ] || fail "unpruned node"
PRUNE_MIB=10000
ALLOWED=0; [ "$(bf_state)" = disabled ] || fail "host turned it off"
OVERRIDE=1; [ "$(bf_state)" = host_setting ] || fail "BITCOIN_EXTRA_CONF"
CHAIN=signet; [ "$(filter_estimate_mib "$CHAIN")" = 1000 ] || fail "signet estimate"
echo "PASS: block filter opt-in helper"
