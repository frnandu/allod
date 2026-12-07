#!/usr/bin/env bash
# Opt-in compact block filters (BIP158) for a pruned node, chosen in Allod's setup wizard
# (SPEC §2.3.2). Allod writes /control/blockfilters-request.json when the owner wants to
# keep them. A pruned node can only keep an index that ran from the genesis block on, so
# the choice is open only while the node is fresh (filters_fresh: the first block file is
# still on disk and no snapshot was loaded yet). bitcoind reads -blockfilterindex only at
# startup: this helper stops bitcoind once, the restart policy brings it back, and the
# entrypoint turns the index on. Started by the entrypoint with BLOCKFILTERS_* describing
# this start, it reports to /control/blockfilters-status.json what the wizard needs:
# whether the choice is still open, disk figures for the free-space check, and the
# index's progress.
set -uo pipefail
CTRL=${BLOCKFILTERS_CTRL:-/control}
DATA=${BLOCKFILTERS_DATA:-/data}
LIB=${BLOCKFILTERS_LIBDIR:-/usr/local/bin}
export SYNC_DATA=$DATA
# shellcheck source=sync-tuning.sh
source "$LIB/sync-tuning.sh"
# shellcheck source=prune-size.sh
source "$LIB/prune-size.sh"
REQ=$CTRL/blockfilters-request.json
ST=$CTRL/blockfilters-status.json
FASTSYNC_ST=$CTRL/fastsync-status.json
RESTARTED=$DATA/.blockfilters-restarted
CHAIN=${BLOCKFILTERS_CHAIN:-main}
ALLOWED=${BLOCKFILTERS_ALLOWED:-1}   # BITCOIN_BLOCKFILTERINDEX
ACTIVE=${BLOCKFILTERS_ACTIVE:-0}     # the index runs in this start of bitcoind
OVERRIDE=${BLOCKFILTERS_OVERRIDE:-0} # BITCOIN_EXTRA_CONF sets blockfilterindex itself
PRUNE_MIB=${BLOCKFILTERS_PRUNE:-0}
TICK=${BLOCKFILTERS_TICK:-30}
log() { echo "[blockfilters] $*" >&2; }
cli() { bitcoin-cli -conf="$DATA/bitcoin.conf" -datadir="$DATA" -rpcclienttimeout=20 "$@"; }

# Approximate size of the finished index in MiB. Mainnet's basic filters are roughly
# 2 % of the block data; the test networks are far smaller.
filter_estimate_mib() {
  case $1 in
    main) echo 12000 ;;
    regtest) echo 0 ;;
    *) echo 1000 ;;
  esac
}

# The owner's choice, as one word for Allod:
#   host_setting  BITCOIN_EXTRA_CONF sets blockfilterindex, the wizard stays out of it
#   disabled      BITCOIN_BLOCKFILTERINDEX=0 on the host
#   active        the index runs (building or synced)
#   restarting    requested; bitcoind restarts to turn it on
#   failed        requested, but the restart did not turn it on
#   after_sync    an unpruned node builds it after the initial sync anyway
#   available     not requested, and still possible
#   too_late      a block filter index can no longer start on this pruned node
bf_state() {
  if [ "$OVERRIDE" = 1 ]; then echo host_setting
  elif [ "$ALLOWED" != 1 ]; then echo disabled
  elif [ "$ACTIVE" = 1 ]; then echo active
  elif [ -f "$REQ" ] && filters_fresh "$CHAIN"; then
    if [ -f "$RESTARTED" ]; then echo failed; else echo restarting; fi
  elif [ "$PRUNE_MIB" = 0 ] || [ "$CHAIN" = regtest ]; then echo after_sync
  elif [ -f "$REQ" ]; then echo too_late
  elif filters_fresh "$CHAIN"; then echo available
  else echo too_late
  fi
}

fastsync_state() {
  sed -n 's/.*"state":"\([a-z_]*\)".*/\1/p' "$FASTSYNC_ST" 2>/dev/null
}

# Index progress from getindexinfo: "height synced", or nothing.
index_progress() {
  local out h s
  out=$(cli getindexinfo "basic block filter index" 2>/dev/null | tr -d ' \n') || return 0
  h=$(printf '%s' "$out" | sed -n 's/.*"best_block_height":\([0-9]*\).*/\1/p')
  s=$(printf '%s' "$out" | sed -n 's/.*"synced":\(true\|false\).*/\1/p')
  [ -n "$h" ] && [ -n "$s" ] && echo "$h $s"
}

report() {
  local state free used idx progress height=null synced=null requested=false dir
  state=$(bf_state)
  dir=$(chain_dir "$CHAIN")
  free=$(df -PB1 "$DATA" 2>/dev/null | awk 'NR == 2 {print $4}' || true)
  used=$(du -sb "$DATA" 2>/dev/null | awk '{print $1}' || true)
  idx=$(du -sb "$dir/indexes/blockfilter" 2>/dev/null | awk '{print $1}' || true)
  if [ "$state" = active ]; then
    progress=$(index_progress || true)
    [ -n "$progress" ] && { height=${progress% *}; synced=${progress#* }; }
  fi
  [ -f "$REQ" ] && requested=true
  printf '{"state":"%s","requested":%s,"chain":"%s","prune_mib":%s,"reserve_mib":%s,"estimate_bytes":%s,"free_bytes":%s,"used_bytes":%s,"index_bytes":%s,"index_height":%s,"index_synced":%s,"updated_at":%s}' \
    "$state" "$requested" "$CHAIN" "$PRUNE_MIB" "$(prune_reserve_mib "$CHAIN")" \
    "$(($(filter_estimate_mib "$CHAIN") * 1024 * 1024))" "${free:-0}" "${used:-0}" "${idx:-0}" \
    "$height" "$synced" "$(date +%s)" >"$ST.tmp" && mv "$ST.tmp" "$ST"
}

# Restarts bitcoind once so the entrypoint can turn the index on. Never while a snapshot
# is being loaded (loadtxoutset would be cut off).
maybe_restart() {
  [ -f "$REQ" ] || { rm -f "$RESTARTED"; return 0; }
  [ "$(bf_state)" = restarting ] || return 0
  [ "$(fastsync_state)" = loading ] && return 0
  touch "$RESTARTED"
  log "block filters requested: restarting bitcoind to build the index from the first block"
  cli stop >/dev/null 2>&1 || rm -f "$RESTARTED"
}

[ "${BLOCKFILTERS_LIB:-0}" = 1 ] && return 0
while true; do
  report
  maybe_restart
  sleep "$TICK"
done
