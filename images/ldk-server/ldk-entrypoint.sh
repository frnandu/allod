#!/usr/bin/env bash
# Renders ldk-server's config.toml from environment variables, runs the managed-mode
# seed handoff (SPEC §2.3.3), publishes credentials for Allod, then starts ldk-server.
set -euo pipefail

# ALLOD_ROOT: where these files are, when Allod updated itself (packaging/archipelago).
# shellcheck source=images/ldk-server/ldk-rpc.sh
source "${ALLOD_ROOT:-}"/usr/local/lib/allod/ldk-rpc.sh
# shellcheck source=images/ldk-server/ldk-lsps2.sh
source "${ALLOD_ROOT:-}"/usr/local/lib/allod/ldk-lsps2.sh
# shellcheck source=images/ldk-server/ldk-announce.sh
source "${ALLOD_ROOT:-}"/usr/local/lib/allod/ldk-announce.sh
# shellcheck source=images/ldk-server/ldk-electrum.sh
source "${ALLOD_ROOT:-}"/usr/local/lib/allod/ldk-electrum.sh
# shellcheck source=images/ldk-server/ldk-chain-problem.sh
source "${ALLOD_ROOT:-}"/usr/local/lib/allod/ldk-chain-problem.sh
# shellcheck source=images/ldk-server/ldk-payment-retry.sh
source "${ALLOD_ROOT:-}"/usr/local/lib/allod/ldk-payment-retry.sh

log() { echo "[ldk-entrypoint] $*" >&2; }
die() { log "error: $*"; exit 1; }

DATA=${LDK_DATA_DIR:-/data}
HANDOFF=${LDK_HANDOFF_DIR:-/handoff}
NETWORK=${LDK_NETWORK:?LDK_NETWORK is required (bitcoin, signet, testnet4, regtest)}
CHAIN=${LDK_CHAIN:-bundled}
SEED_HANDOFF=${LDK_SEED_HANDOFF:-true}
# Anchor channels keep a per-channel on-chain reserve for fee bumps. Allod sets it to
# zero so inbound anchor channels (including LSP-funded ones) work without an on-chain
# balance. See SPEC §2.3.2. Operators can restore a safety margin by setting this.
ANCHOR_RESERVE=${LDK_ANCHOR_PER_CHANNEL_RESERVE_SATS:-0}
case "$ANCHOR_RESERVE" in ''|*[!0-9]*) die "LDK_ANCHOR_PER_CHANNEL_RESERVE_SATS must be a non-negative integer" ;; esac
retry_setting=$(payment_retry_setting)
# Space-separated directories that receive tls.crt and admin.macaroon after start.
CREDENTIALS_DIRS=${LDK_CREDENTIALS_DIRS:-$HANDOFF}

case "$NETWORK" in bitcoin|signet|testnet|testnet4|regtest) ;; *) die "unknown LDK_NETWORK $NETWORK" ;; esac

toml_str() { # quote a TOML basic string
  local s=${1//\\/\\\\}; s=${s//\"/\\\"}; printf '"%s"' "$s"
}
toml_list() { # comma-separated -> TOML array of strings
  local out="" item
  IFS=',' read -ra items <<<"$1"
  for item in "${items[@]}"; do
    item=$(echo "$item" | xargs)
    [ -n "$item" ] && out+="${out:+, }$(toml_str "$item")"
  done
  printf '[%s]' "$out"
}

# --- chain backend --------------------------------------------------------------
# LDK_CHAIN and the LDK_* settings are the stack's default. The owner can switch the
# source in Allod's Settings, which writes $HANDOFF/chain-source.json:
#   {"kind": "default"}                                   back to the default
#   {"kind": "bitcoind", "rpc_address", "rpc_user", "rpc_password"}   external Core
#   {"kind": "electrum" | "esplora", "url"}               external server
# plus an "id" that is echoed into chain-source.active.json, which reports the source
# ldk-server started with. A new choice restarts ldk-server (watch_chain_source).
CHAIN_REQUEST=$HANDOFF/chain-source.json
CHAIN_ACTIVE=$HANDOFF/chain-source.active.json
CHAIN_PROBLEM=$HANDOFF/chain-source.problem.json
chain_request_sum=$(cksum 2>/dev/null <"$CHAIN_REQUEST" || true)
chain_request_id=""
if [ -s "$CHAIN_REQUEST" ]; then
  req() { jq -r --arg k "$1" '.[$k] // empty' "$CHAIN_REQUEST" 2>/dev/null || true; }
  req_kind=$(req kind)
  case "$req_kind" in
    default) ;;
    electrum|esplora)
      if [ -n "$(req url)" ]; then
        CHAIN=$req_kind
        if [ "$req_kind" = electrum ]; then LDK_ELECTRUM_URL=$(req url); else LDK_ESPLORA_URL=$(req url); fi
      else
        log "ignoring $CHAIN_REQUEST: no url"
      fi
      ;;
    bitcoind)
      if [ -n "$(req rpc_address)" ] && [ -n "$(req rpc_token)" ]; then
        # A node that takes a hex token (Authorization: Bearer): only allod-chain-proxy
        # can send that, so ldk-server gets a user and the token towards the proxy.
        CHAIN=external-bitcoind
        LDK_BITCOIND_RPC_ADDRESS=$(req rpc_address)
        LDK_BITCOIND_RPC_USER=token
        LDK_BITCOIND_RPC_PASS=$(req rpc_token)
        CHAIN_PROXY_RPC_BEARER=1
      elif [ -n "$(req rpc_address)" ] && [ -n "$(req rpc_user)" ] && [ -n "$(req rpc_password)" ]; then
        CHAIN=external-bitcoind
        LDK_BITCOIND_RPC_ADDRESS=$(req rpc_address)
        LDK_BITCOIND_RPC_USER=$(req rpc_user)
        LDK_BITCOIND_RPC_PASS=$(req rpc_password)
      else
        log "ignoring $CHAIN_REQUEST: rpc_address and rpc_user with rpc_password, or rpc_token, are required"
      fi
      ;;
    *) log "ignoring $CHAIN_REQUEST: unknown kind '$req_kind'" ;;
  esac
  chain_request_id=$(req id)
  log "chain source from Allod settings: $req_kind"
fi

# --- what this binary is built on (ldk-node, rust-lightning), for Allod's node page ---------
VERSIONS=${ALLOD_ROOT:-}/usr/local/share/allod/ldk-versions.json
if [ -s "$VERSIONS" ] && mkdir -p "$HANDOFF" 2>/dev/null; then
  if ! { install -m 0444 "$VERSIONS" "$HANDOFF/ldk-versions.json.tmp" 2>/dev/null &&
    mv -f "$HANDOFF/ldk-versions.json.tmp" "$HANDOFF/ldk-versions.json"; }; then
    log "could not publish $VERSIONS to $HANDOFF"
  fi
fi

# --- connectivity from Allod's Settings → Lightning (SPEC §12.7.2) -----------------------
# LDK_LISTEN is the node's port inside the stack (Tor's onion service and the gateway
# tunnel connect there); LDK_HOST_LISTEN, when set, is the port Compose publishes on the
# host. Without a choice in Allod the node listens on both and announces LDK_ANNOUNCE.
# Allod writes $HANDOFF/lightning-announce.json:
#   {"addresses": ["203.0.113.10:9735", "<onion>.onion:9735"], "listen": "internal"}
# listen: loopback (private: nobody can connect), internal (Tor and gateway only, the
# host port stays closed), all (also the host port). With "listen" its addresses replace
# LDK_ANNOUNCE; an older file without it adds them in front. A change restarts
# ldk-server (watch_settings). LDK_PRIVATE_LISTEN replaces the loopback listener of a
# private node: the regtest stack sets the internal one, so Bob and Carol, which run next
# to it, can still open channels to it (development only).
ANNOUNCE_REQUEST=$HANDOFF/lightning-announce.json
announce_request_sum=$(cksum 2>/dev/null <"$ANNOUNCE_REQUEST" || true)
ANNOUNCE=${LDK_ANNOUNCE:-}
INTERNAL_LISTEN=${LDK_LISTEN:-0.0.0.0:9735}
LISTEN=$INTERNAL_LISTEN${LDK_HOST_LISTEN:+,$LDK_HOST_LISTEN}
if [ -s "$ANNOUNCE_REQUEST" ]; then
  from_allod=$(jq -r '(.addresses // [])[] | select(type == "string" and test("^[0-9A-Za-z.:\\[\\]-]+:[0-9]+$"))' \
    "$ANNOUNCE_REQUEST" 2>/dev/null | paste -sd, - || true)
  listen_mode=$(jq -r '.listen // empty' "$ANNOUNCE_REQUEST" 2>/dev/null || true)
  case "$listen_mode" in
    "")
      if [ -n "$from_allod" ]; then
        # Drop duplicates, keeping the first of each.
        ANNOUNCE=$(printf '%s\n' "$from_allod,$ANNOUNCE" | tr ',' '\n' | sed 's/^ *//; s/ *$//' \
          | awk 'NF && !seen[$0]++' | paste -sd, -)
        log "announced addresses from Allod settings: $from_allod"
      fi
      ;;
    loopback|internal|all)
      ANNOUNCE=$from_allod
      case "$listen_mode" in
        loopback) LISTEN=${LDK_PRIVATE_LISTEN:-127.0.0.1:${INTERNAL_LISTEN##*:}} ;;
        internal) LISTEN=$INTERNAL_LISTEN ;;
      esac
      log "connectivity from Allod settings: listen $listen_mode, announce ${ANNOUNCE:-nothing}"
      ;;
    *) log "ignoring $ANNOUNCE_REQUEST: unknown listen '$listen_mode'" ;;
  esac
fi
resolve_announce

# Allod's Settings → Lightning → Liquidity writes $HANDOFF/lsps2.json (read below, with the
# LSPS2 settings); taken here so a change made while this script waits restarts it too.
LSPS2_REQUEST=$HANDOFF/lsps2.json
LSPS2_ACTIVE=$HANDOFF/lsps2.active.json
# Size and time too: a file ldk-server cannot read still shows a change (and the restart
# then reports it as unreadable).
lsps2_sig() { stat -c '%s %Y' "$LSPS2_REQUEST" 2>/dev/null; cksum 2>/dev/null <"$LSPS2_REQUEST" || true; }
lsps2_request_sum=$(lsps2_sig)

# A new choice in Allod (chain source, announced addresses, LSP) stops this script and
# ldk-server, and the container exits with RESTART_EXIT so the restart policy starts it
# again with the new settings. Not 0: a node that shuts down cleanly exits 0, which
# `restart: on-failure` (umbrelOS) would leave stopped. Started before the waits below, so
# a node stuck waiting for an unreachable or syncing bitcoind can be pointed elsewhere.
RESTART_EXIT=75
RESTART_MARK=/tmp/ldk-restart-requested
rm -f "$RESTART_MARK"
request_restart() {
  log "$1 changed in Allod settings; restarting ldk-server"
  : >"$RESTART_MARK"
  kill -TERM $$
}
watch_settings() {
  while sleep 5; do
    if [ "$(cksum 2>/dev/null <"$CHAIN_REQUEST" || true)" != "$chain_request_sum" ]; then
      request_restart "chain source"
      return
    fi
    if [ "$(cksum 2>/dev/null <"$ANNOUNCE_REQUEST" || true)" != "$announce_request_sum" ]; then
      request_restart "connectivity"
      return
    fi
    if [ "$(lsps2_sig)" != "$lsps2_request_sum" ]; then
      request_restart "LSPS2 LSP"
      return
    fi
  done
}
# Until ldk-server runs, a TERM ends this script at once (still a restart when asked).
trap 'if [ -e "$RESTART_MARK" ]; then exit "$RESTART_EXIT"; fi; exit 143' TERM
trap 'exit 130' INT
watch_settings &

# ldk-node has no Electrum client any more: an Electrum stack (or choice in Allod) moves to
# Esplora (electrum_to_esplora). Allod's settings show the source ldk-server reports.
from_electrum=""
if [ "$CHAIN" = electrum ]; then
  from_electrum=${LDK_ELECTRUM_URL:-none}
  LDK_ESPLORA_URL=$(electrum_to_esplora "${LDK_ELECTRUM_URL:-}")
  CHAIN=esplora
  if [ -n "$LDK_ESPLORA_URL" ]; then
    log "Electrum is no longer supported: using Esplora server $LDK_ESPLORA_URL instead of $from_electrum"
  fi
fi

n=0
while [ "$CHAIN" = esplora ] && [ -z "${LDK_ESPLORA_URL:-}" ]; do
  if [ $((n % 60)) = 0 ]; then
    if [ -n "$from_electrum" ]; then
      log "Electrum ($from_electrum) is no longer supported and has no known Esplora server: pick an Esplora server or Bitcoin Core node in Allod (Settings > Bitcoin > Chain source) or set LDK_ESPLORA_URL"
    else
      log "no esplora server set: pick one in Allod (Settings > Bitcoin > Chain source) or set LDK_ESPLORA_URL"
    fi
  fi
  n=$((n + 1))
  sleep 5
done

chain_section=""
chain_url=""
uses_bitcoind=false
case "$CHAIN" in
  bundled|external-bitcoind|bundled-rest)
    uses_bitcoind=true
    : "${LDK_BITCOIND_RPC_ADDRESS:?LDK_BITCOIND_RPC_ADDRESS is required for chain mode $CHAIN}"
    : "${LDK_BITCOIND_RPC_USER:?LDK_BITCOIND_RPC_USER is required}"
    : "${LDK_BITCOIND_RPC_PASS:?LDK_BITCOIND_RPC_PASS is required}"
    ;;
  esplora)
    chain_url=$LDK_ESPLORA_URL
    chain_section="[esplora]
server_url = $(toml_str "$chain_url")"
    ;;
  *) die "unknown LDK_CHAIN $CHAIN (bundled, bundled-rest, external-bitcoind, esplora)" ;;
esac
if $uses_bitcoind; then
  prepare_bitcoind_rpc_credentials || die "bitcoind RPC credentials contain unsupported characters"
fi
# The bitcoind Allod's settings show, whatever stands in between.
BITCOIND_ADDRESS=${LDK_BITCOIND_RPC_ADDRESS:-}

# --- chain proxy ------------------------------------------------------------------------
# While bitcoind holds its chain lock for long stretches (background validation after a
# fast sync, large flushes), every chain call waits 5-100 s; ldk-node gives up on the tip
# after 10 s and exits, and later lags the chain. allod-chain-proxy
# (crates/allod-chain-proxy) answers those calls from what bitcoind last said, fetched
# with patience, and passes the rest (fees, mempool, broadcasts) through unchanged. A tip
# bitcoind has not confirmed for 20 min is not shown. Credentials go by environment only.
# LDK_CHAIN_PROXY=false talks to bitcoind directly.
if $uses_bitcoind && [ "${CHAIN_PROXY_RPC_BEARER:-}" = 1 ] &&
  { [ "${LDK_CHAIN_PROXY:-true}" != true ] || ! command -v allod-chain-proxy >/dev/null; }; then
  chain_problem "This installation cannot use a Bitcoin node with an RPC token: allod-chain-proxy is missing or turned off."
  die "a Bitcoin node with an RPC token needs allod-chain-proxy (LDK_CHAIN_PROXY must not be false)"
fi
if $uses_bitcoind && [ "${LDK_CHAIN_PROXY:-true}" = true ] && command -v allod-chain-proxy >/dev/null; then
  CHAIN_PROXY_ADDRESS=127.0.0.1:${LDK_CHAIN_PROXY_PORT:-8331}
  chain_proxy_rest=${LDK_BITCOIND_REST_ADDRESS:-$LDK_BITCOIND_RPC_ADDRESS}
  run_chain_proxy() {
    while true; do
      CHAIN_PROXY_UPSTREAM=$BITCOIND_ADDRESS CHAIN_PROXY_REST_UPSTREAM=$chain_proxy_rest \
        CHAIN_PROXY_RPC_USER=$LDK_BITCOIND_RPC_USER CHAIN_PROXY_RPC_PASS=$LDK_BITCOIND_RPC_PASS \
        CHAIN_PROXY_RPC_BEARER=${CHAIN_PROXY_RPC_BEARER:-} \
        CHAIN_PROXY_LISTEN=$CHAIN_PROXY_ADDRESS allod-chain-proxy 2>&1 | sed -u 's/^/[chain-proxy] /' >&2
      log "chain proxy stopped; starting it again"
      sleep 1
    done
  }
  run_chain_proxy &
  # ldk-server and this script's own checks ask through it.
  LDK_BITCOIND_RPC_ADDRESS=$CHAIN_PROXY_ADDRESS
  LDK_BITCOIND_REST_ADDRESS=$CHAIN_PROXY_ADDRESS
  log "chain proxy on $CHAIN_PROXY_ADDRESS for bitcoind at $BITCOIND_ADDRESS"
fi
if $uses_bitcoind; then
  chain_section="[bitcoind]
rpc_address = $(toml_str "$LDK_BITCOIND_RPC_ADDRESS")
rpc_user = $(toml_str "$LDK_BITCOIND_RPC_USER")
rpc_password = $(toml_str "$LDK_BITCOIND_RPC_PASS")"
  if [ "$CHAIN" = bundled-rest ]; then
    chain_section+="
rest_address = $(toml_str "${LDK_BITCOIND_REST_ADDRESS:-$LDK_BITCOIND_RPC_ADDRESS}")"
  fi
fi
# Report the source (never the RPC password) for Allod's Settings and /api/info.
mkdir -p "$HANDOFF"
rm -f "$CHAIN_ACTIVE.tmp"
if $uses_bitcoind; then active_kind=bitcoind; else active_kind=$CHAIN; fi
if ! { jq -n --arg mode "$CHAIN" --arg kind "$active_kind" --arg url "$chain_url" \
         --arg rpc "$($uses_bitcoind && echo "$BITCOIND_ADDRESS")" --arg id "$chain_request_id" \
         '{mode: $mode, kind: $kind, request_id: $id}
          + (if $url != "" then {url: $url} else {} end)
          + (if $rpc != "" then {rpc_address: $rpc} else {} end)' >"$CHAIN_ACTIVE.tmp" \
       && chmod 0444 "$CHAIN_ACTIVE.tmp" && mv -f "$CHAIN_ACTIVE.tmp" "$CHAIN_ACTIVE"; }; then
  log "could not write $CHAIN_ACTIVE"
fi

# Wait for bitcoind so the first start does not fail on a cold stack. Through the proxy:
# until it has bitcoind's tip, however long a busy bitcoind takes (ldk-node needs the tip
# within 10 s of starting).
if [ -n "${CHAIN_PROXY_ADDRESS:-}" ]; then
  n=0
  until curl -fsS --max-time 5 "http://$CHAIN_PROXY_ADDRESS/ready" >/dev/null 2>&1; do
    (( n % 15 == 0 )) && log "waiting for bitcoind at $BITCOIND_ADDRESS to answer its chain tip (slow while it validates the chain in the background or flushes); ldk-server starts when it does"
    if (( n % 15 == 5 )); then
      why=$(bitcoind_problem "$BITCOIND_ADDRESS")
      if [ -n "$why" ]; then log "$why"; chain_problem "$why"; else chain_problem_solved; fi
    fi
    n=$((n + 1))
    sleep 2
  done
  (( n == 0 )) || log "bitcoind answered its chain tip"
elif $uses_bitcoind; then
  for i in $(seq 1 120); do
    if info=$(bitcoind_rpc getblockchaininfo 2>/dev/null) && [ "$info" != null ]; then break; fi
    if [ $((i % 15)) = 5 ]; then
      why=$(bitcoind_problem "$BITCOIND_ADDRESS")
      if [ -n "$why" ]; then log "$why"; chain_problem "$why"; else chain_problem_solved; fi
    fi
    [ "$i" = 120 ] && die "bitcoind at $LDK_BITCOIND_RPC_ADDRESS not reachable"
    [ $((i % 10)) = 1 ] && log "waiting for bitcoind at $LDK_BITCOIND_RPC_ADDRESS"
    sleep 2
  done
fi

chain_problem_solved

# ldk-node retries fee estimation against bitcoind without backoff; during initial block
# download bitcoind cannot estimate fees, and the retries exhaust local ports (os error 99).
# Start ldk-server only once bitcoind has left IBD (SPEC open item O-12).
if $uses_bitcoind && [ "${LDK_WAIT_FOR_IBD:-true}" = true ]; then
  n=0
  while true; do
    # A failed or slow call (bitcoind is busy during IBD) means "keep waiting".
    if info=$(bitcoind_rpc getblockchaininfo 2>/dev/null) \
      && [ "$(echo "$info" | jq -r .initialblockdownload)" = false ]; then
      break
    fi
    if (( n % 10 == 0 )); then
      progress=$(echo "${info:-null}" | jq -r 'if . == null then "bitcoind busy" else "\(.blocks)/\(.headers) blocks, \(.verificationprogress * 100 | floor)%" end' 2>/dev/null || echo "bitcoind busy")
      log "bitcoind initial block download: $progress; ldk-server starts when it finishes"
    fi
    n=$((n + 1))
    sleep 30
  done
  log "bitcoind finished initial block download"
fi

# --- LSPS2 LSPs for just-in-time (JIT) receive channels (SPEC §2.3) --------------------
# LDK_LSPS2_LSP is one or more pubkey@host:port, comma-separated; empty or unset disables
# the liquidity source. LDK_LSPS2_LSP_TOKEN holds their tokens in the same order. A token
# authenticates us to the LSP's LSPS2 API; trust_peer_0conf additionally accepts
# 0-conf channels from the LSP (payments land without waiting for a confirmation).
# Allod's settings can replace all of it with several LSPs (lsps2_resolve, ldk-lsps2.sh):
# ldk-node asks each for an offer and takes the cheapest for the payment.
case "${LDK_LSPS2_LSP_TRUST_0CONF:-false}" in true|false) ;; *) die "LDK_LSPS2_LSP_TRUST_0CONF must be true or false" ;; esac
# The most an LSP may take for opening a channel, BOLT11 and BOLT12 alike (10,000 sats
# unless Allod's settings say otherwise).
[[ "${LDK_LSPS2_MAX_FEE_MSAT:-0}" =~ ^[0-9]+$ ]] || die "LDK_LSPS2_MAX_FEE_MSAT must be a whole number of msat"
if ! lsps2_stack; then
  die "LDK_LSPS2_LSP must be pubkey@host:port (comma-separated for several), got: $STACK_BAD"
fi
lsps2_resolve "$LSPS2_REQUEST"
liquidity_section=""
for i in "${!LSPS2_LSPS[@]}"; do
  lsp=${LSPS2_LSPS[$i]}
  [ -n "$liquidity_section" ] || liquidity_section="
[liquidity]
lsps2_max_total_lsp_fee_limit_msat = $LSPS2_MAX_FEE_MSAT"
  liquidity_section+="
[[liquidity.lsps_client]]
node_pubkey = $(toml_str "$(echo "${lsp%@*}" | tr 'A-F' 'a-f')")
address = $(toml_str "${lsp##*@}")"
  if [ -n "${LSPS2_TOKENS[$i]}" ]; then
    liquidity_section+="
token = $(toml_str "${LSPS2_TOKENS[$i]}")"
  fi
  liquidity_section+="
trust_peer_0conf = $LSPS2_TRUST_0CONF"
  log "LSPS2 LSP configured: ${lsp%@*} ($LSPS2_TRUST_0CONF 0conf)"
done
# What ldk-server starts with, for Allod (JIT receive on or off, whether a saved change is
# in effect yet and what became of it), and when this start began: the settings page
# follows a restart by it. Never the tokens.
rm -f "$LSPS2_ACTIVE.tmp"
if ! { printf '%s\n' "${LSPS2_LSPS[@]}" | jq -R . | jq -s --argjson trust "$LSPS2_TRUST_0CONF" \
         --argjson at "$(date +%s)" --arg status "$LSPS2_REQUEST_STATUS" --arg error "$LSPS2_REQUEST_ERROR" \
         --argjson max_fee "$LSPS2_MAX_FEE_MSAT" \
         '{lsps: map(select(. != "")), trust_0conf: $trust, max_fee_msat: $max_fee, started_at: $at, request: $status}
          + (if $error != "" then {request_error: $error} else {} end)' >"$LSPS2_ACTIVE.tmp" \
     && chmod 0444 "$LSPS2_ACTIVE.tmp" && mv -f "$LSPS2_ACTIVE.tmp" "$LSPS2_ACTIVE"; }; then
  log "could not write $LSPS2_ACTIVE"
fi

# On mainnet ldk-node refuses to start without fee estimates (it would misprice
# force-close and sweep transactions). A fresh node, especially one synced from a
# snapshot or with blocksonly, has none yet: bitcoind learns them from transactions it
# sees enter its mempool and confirm, usually within an hour of normal operation.
# Wait for estimates at every target ldk-node uses instead of crash-looping.
fee_ready() {
  local t
  for t in 2 6 12 144 1008; do
    bitcoind_rpc estimatesmartfee "[$t]" 2>/dev/null | jq -e '.feerate' >/dev/null || return 1
  done
}
if $uses_bitcoind && [ "$NETWORK" = bitcoin ] && [ "${LDK_WAIT_FOR_FEES:-true}" = true ]; then
  n=0
  until fee_ready; do
    if (( n % 10 == 0 )); then
      log "waiting for bitcoind fee estimates (learned from new blocks and mempool transactions); ldk-server starts when they are available"
    fi
    n=$((n + 1))
    sleep 30
  done
  log "bitcoind fee estimates available"
fi

# ldk-node reads the chain tip from Bitcoin Core while it starts and gives up after 10 s
# (ldk-node #1276: every build needs a known tip). A bitcoind that holds its chain lock for
# long stretches (background validation after a fast sync, a large flush) answers slower,
# and ldk-server would exit and restart over and over. Start it once bitcoind answers the
# tip (getbestblockhash, getblockheader) within 8 s, twice in a row.
tip_quick() {
  local hash
  hash=$(BITCOIND_RPC_MAX_TIME=8 bitcoind_rpc getbestblockhash 2>/dev/null | jq -r 'strings') \
    && [ -n "$hash" ] \
    && BITCOIND_RPC_MAX_TIME=8 bitcoind_rpc getblockheader "[\"$hash\"]" 2>/dev/null | jq -e '.height' >/dev/null
}
if $uses_bitcoind && [ "${LDK_WAIT_FOR_TIP:-true}" = true ]; then
  n=0 ok=0
  while [ "$ok" -lt 2 ]; do
    if tip_quick; then
      ok=$((ok + 1))
    else
      ok=0
      if (( n % 6 == 0 )); then
        why="bitcoind is busy"
        # Two chainstates: a fast-synced node still validates the chain in the background.
        if [ "$(BITCOIND_RPC_MAX_TIME=8 bitcoind_rpc getchainstates 2>/dev/null | jq -r '.chainstates | length' 2>/dev/null)" = 2 ]; then
          why="bitcoind is validating the chain in the background after a fast sync"
        fi
        log "waiting for bitcoind to answer the chain tip within 8 s ($why); ldk-server starts when it does"
      fi
      n=$((n + 1))
    fi
    sleep 5
  done
  (( n == 0 )) || log "bitcoind answers the chain tip again"
fi

# --- gossip: RGS from the local gossip sidecar by default (SPEC §2.3.2 rule 5) -----
GOSSIP=${LDK_GOSSIP:-rgs}
RGS_URL=${LDK_RGS_URL:-http://gossip:8090/snapshot}
RGS_WAIT=${LDK_RGS_WAIT_SECS:-600}
if [ "$GOSSIP" = auto ]; then
  GOSSIP=p2p
  if $uses_bitcoind && [ "$NETWORK" = bitcoin ] && [ "$(echo "$info" | jq -r '.pruned')" = true ]; then
    GOSSIP=rgs
  fi
fi
case "$GOSSIP" in p2p|rgs) ;; *) die "LDK_GOSSIP must be auto, p2p or rgs" ;; esac
# RGS is not a fallback-capable source in ldk-node: with rgs_server_url set the routing
# handler ignores inbound gossip, and ldk-node fetches a snapshot once at start and then
# hourly. Wait until the server is ready, so the first fetch already gets the full graph:
# the local sidecar answers 503 until its graph synced and funding outputs were checked
# (minutes on a new stack, immediate afterwards). Connection errors and 503 count as not
# ready; any other answer means the server is up. If it never gets ready, start in p2p.
rgs_ready() {
  local code
  code=$(curl -sS -o /dev/null -w '%{http_code}' -I --max-time 5 "$RGS_URL" 2>/dev/null) || return 1
  [ "$code" != 000 ] && [ "$code" != 503 ]
}
# The local sidecar's /status (next to /snapshot) tells when it cannot get ready soon: its
# funding check waits for a bitcoind still in initial block download, or its last scan
# failed (it retries, but slowly). Waiting out RGS_WAIT then only delays the node, on every restart. Prints why;
# other servers have no such page and are simply waited for.
rgs_blocked() {
  local status
  status=$(curl -fsS --max-time 5 "${RGS_URL%/*}/status" 2>/dev/null) || return 1
  jq -er 'if .verify.waiting_for_chain != null then
            "its bitcoind is still syncing (funding check waits for it)"
          elif .verify.last_error != null then
            "its funding check failed: \(.verify.last_error)"
          else empty end' <<<"$status" 2>/dev/null
}
if [ "$GOSSIP" = rgs ]; then
  waited=0
  until rgs_ready; do
    if [ "$waited" -ge "$RGS_WAIT" ]; then
      log "RGS server not ready at $RGS_URL after ${RGS_WAIT}s; falling back to p2p gossip"
      GOSSIP=p2p
      break
    fi
    if why=$(rgs_blocked); then
      log "RGS server at $RGS_URL cannot get ready soon: $why; falling back to p2p gossip"
      GOSSIP=p2p
      break
    fi
    [ $((waited % 60)) = 0 ] && log "waiting for RGS server at $RGS_URL (gossip graph sync, funding check)"
    sleep 5
    waited=$((waited + 5))
  done
fi
log "network=$NETWORK chain=$CHAIN gossip=$GOSSIP"

# --- config.toml --------------------------------------------------------------------
mkdir -p "$DATA"
{
  echo "[node]"
  echo "network = $(toml_str "$NETWORK")"
  echo "listening_addresses = $(toml_list "$LISTEN")"
  [ -n "$ANNOUNCE" ] && echo "announcement_addresses = $(toml_list "$ANNOUNCE")"
  echo "grpc_service_address = $(toml_str "${LDK_GRPC_ADDRESS:-0.0.0.0:3536}")"
  # Optional: without an alias the node stays private (ldk-node announces no channels).
  [ -n "$ALIAS" ] && echo "alias = $(toml_str "$ALIAS")"
  echo "anchor_per_channel_reserve_sats = $ANCHOR_RESERVE"
  echo "$retry_setting"
  [ "$GOSSIP" = rgs ] && echo "rgs_server_url = $(toml_str "$RGS_URL")"
  [ -n "${LDK_PATHFINDING_SCORES_URL+x}" ] && echo "pathfinding_scores_source_url = $(toml_str "$LDK_PATHFINDING_SCORES_URL")"
  echo
  echo "[storage.disk]"
  echo "dir_path = $(toml_str "$DATA")"
  if [ -n "${LDK_POSTGRES_URL:-}" ]; then
    echo
    echo "[storage.postgres]"
    echo "connection_string = $(toml_str "$LDK_POSTGRES_URL")"
    echo "db_name = $(toml_str "${LDK_POSTGRES_DB:-ldk_node}")"
  fi
  echo
  echo "[log]"
  echo "level = $(toml_str "${LDK_LOG_LEVEL:-Info}")"
  echo "log_to_file = false"
  echo
  echo "[tls]"
  echo "hosts = $(toml_list "${LDK_TLS_HOSTS:-ldk-server}")"
  if [ -n "${LDK_TOR_PROXY:-}" ]; then
    echo
    echo "[tor]"
    echo "proxy_address = $(toml_str "$LDK_TOR_PROXY")"
  fi
  echo
  echo "$chain_section"
  echo "$liquidity_section"
} >"$DATA/config.toml"
chmod 0600 "$DATA/config.toml"

# --- seed handoff ---------------------------------------------------------------------
extra_args=()
if [ ! -f "$DATA/keys_mnemonic" ] && [ "$SEED_HANDOFF" = true ]; then
  log "waiting for the recovery phrase in $HANDOFF/keys_mnemonic (finish setup in the Allod UI)"
  n=0
  until [ -s "$HANDOFF/keys_mnemonic" ]; do
    sleep 2; n=$((n + 1))
    [ $((n % 30)) = 0 ] && log "still waiting for $HANDOFF/keys_mnemonic"
  done
  words=$(wc -w <"$HANDOFF/keys_mnemonic")
  [ "$words" = 12 ] || [ "$words" = 24 ] || die "keys_mnemonic must hold 12 or 24 words"
  install -m 0400 "$HANDOFF/keys_mnemonic" "$DATA/keys_mnemonic"
  rm -f "$HANDOFF/keys_mnemonic"
  if [ -s "$HANDOFF/rescan_from_height" ]; then
    extra_args+=(--rescan-from-height "$(tr -dc 0-9 <"$HANDOFF/rescan_from_height")")
    rm -f "$HANDOFF/rescan_from_height"
  fi
  log "recovery phrase installed"
fi

# --- publish credentials for Allod / tools once ldk-server created them ----------------
publish_credentials() {
  local mac="$DATA/$NETWORK/macaroons/admin.macaroon" dir
  for _ in $(seq 1 900); do
    [ -s "$DATA/tls.crt" ] && [ -s "$mac" ] && break
    sleep 1
  done
  [ -s "$mac" ] || { log "credentials did not appear; not publishing"; return; }
  for dir in $CREDENTIALS_DIRS; do
    mkdir -p "$dir"
    install -m 0444 "$DATA/tls.crt" "$dir/tls.crt.tmp" && mv -f "$dir/tls.crt.tmp" "$dir/tls.crt"
    # Once Allod has its own scoped macaroon it marks the handoff directory; the admin
    # macaroon is then no longer published there (SPEC §2.3.3).
    if [ "$dir" = "$HANDOFF" ] && [ -e "$HANDOFF/.provisioned" ]; then
      rm -f "$dir/admin.macaroon"
      continue
    fi
    install -m "${LDK_CREDENTIALS_MODE:-0440}" "$mac" "$dir/admin.macaroon.tmp" && mv -f "$dir/admin.macaroon.tmp" "$dir/admin.macaroon"
  done
  log "published tls.crt and admin.macaroon to: $CREDENTIALS_DIRS"
}
publish_credentials &

# Give Docker healthchecks only node:read. CLI discovers token from private HOME,
# keeping reusable credential out of argv and preventing healthcheck compromise from
# granting payment, channel, peer, on-chain or macaroon administration.
provision_healthcheck() {
  local admin_mac="$DATA/$NETWORK/macaroons/admin.macaroon"
  local health_home="$DATA/.healthcheck"
  local health_mac="$health_home/.ldk-server/bitcoin/macaroons/admin.macaroon"
  local grpc="${LDK_GRPC_ADDRESS:-0.0.0.0:3536}"
  local admin_home created token tmp i ready=false
  for _ in $(seq 1 900); do
    [ -s "$DATA/tls.crt" ] && [ -s "$admin_mac" ] && break
    sleep 1
  done
  [ -s "$admin_mac" ] || { log "healthcheck: admin credential did not appear"; return; }

  mkdir -p "$health_home/.ldk-server/bitcoin/macaroons"
  chmod 0700 "$health_home" "$health_home/.ldk-server" \
    "$health_home/.ldk-server/bitcoin" "$health_home/.ldk-server/bitcoin/macaroons"
  admin_home=$(mktemp -d "$DATA/.healthcheck-admin.XXXXXX")
  trap 'rm -rf "$admin_home"' EXIT
  mkdir -p "$admin_home/.ldk-server/bitcoin/macaroons"
  chmod 0700 "$admin_home" "$admin_home/.ldk-server" \
    "$admin_home/.ldk-server/bitcoin" "$admin_home/.ldk-server/bitcoin/macaroons"
  ln -s "$admin_mac" "$admin_home/.ldk-server/bitcoin/macaroons/admin.macaroon"
  for _ in $(seq 1 300); do
    if HOME="$admin_home" ldk-server-cli \
        -b "127.0.0.1:${grpc##*:}" -t "$DATA/tls.crt" get-node-info \
        >/dev/null 2>&1; then
      ready=true
      break
    fi
    sleep 1
  done
  [ "$ready" = true ] || { log "healthcheck: ldk-server did not become ready"; return; }
  if [ -s "$health_mac" ] && HOME="$health_home" \
      ldk-server-cli -b "127.0.0.1:${grpc##*:}" -t "$DATA/tls.crt" get-node-info \
      >/dev/null 2>&1; then
    return
  fi

  for i in 1 2 3; do
    if created=$(HOME="$admin_home" ldk-server-cli \
        -b "127.0.0.1:${grpc##*:}" -t "$DATA/tls.crt" \
        create-macaroon "allod-healthcheck-$(date +%s)-$i" \
        --permissions node:read 2>/dev/null) \
      && token=$(printf '%s' "$created" | jq -er '.token'); then
      tmp="$health_mac.tmp.$$"
      umask 077
      printf '%s\n' "$token" >"$tmp"
      chmod 0400 "$tmp"
      mv -f "$tmp" "$health_mac"
      log "installed scoped healthcheck credential"
      return
    fi
    sleep 1
  done
  log "healthcheck: could not create scoped credential"
}
provision_healthcheck &

# --- initial peers ---------------------------------------------------------------------------
# LDK only requests a full gossip sync (a two-week window) from the first five
# gossip-capable connections per process; reconnections count, and every later
# peer only carries updates from the last hour. Connecting a few well-connected
# seeds right after startup keeps those five slots useful, so a restart cannot end
# up stuck on a partial graph again.
# Connections are persisted, so the node retries them on subsequent starts as well.
seed_peers() {
  [ -n "${LDK_BOOTSTRAP_PEERS:-}" ] || return 0
  mac="$DATA/$NETWORK/macaroons/admin.macaroon"
  grpc=${LDK_GRPC_ADDRESS:-0.0.0.0:3536}
  i=0
  while [ ! -s "$mac" ] && [ "$i" -lt 60 ]; do
    sleep 1
    i=$((i+1))
  done
  [ -s "$mac" ] || { log "bootstrap peers: credentials not ready; skipping"; return 0; }
  home=$(mktemp -d)
  mkdir -p "$home/.ldk-server/$NETWORK/macaroons"
  cp "$mac" "$home/.ldk-server/$NETWORK/macaroons/admin.macaroon"
  cp "$DATA/tls.crt" "$home/.ldk-server/tls.crt" 2>/dev/null || true
  old_ifs=$IFS
  IFS=', '
  for peer in $LDK_BOOTSTRAP_PEERS; do
    [ -n "$peer" ] || continue
    ok=false
    for _ in 1 2 3; do
      if HOME="$home" ldk-server-cli -b "127.0.0.1:${grpc##*:}" connect-peer --persist "$peer" >/dev/null 2>&1; then
        ok=true
        break
      fi
      sleep 2
    done
    if [ "$ok" = true ]; then
      log "bootstrap peer connected: ${peer%%@*}"
    else
      log "bootstrap peer unavailable: ${peer%%@*}"
    fi
  done
  IFS=$old_ifs
  rm -rf "$home"
}
seed_peers &

# ldk-server runs as a child, not through exec: this script must outlive it to tell a
# restart Allod asked for (RESTART_EXIT) from a stop (docker stop: 0 after a clean shutdown).
run=("${ALLOD_ROOT:-}/usr/local/bin/ldk-server" "$DATA/config.toml" "${extra_args[@]}")
if [ -n "${LITESTREAM_REPLICA_URL:-}" ]; then
  run=("${ALLOD_ROOT:-}/usr/local/bin/ldk-restore-fence.sh" "${run[@]}")
fi
"${run[@]}" &
node_pid=$!
# Runs from the TERM/INT traps below, which shellcheck cannot follow.
# shellcheck disable=SC2317
stop_node() { # signal -> waits for ldk-server's shutdown, then exits
  kill "-$1" "$node_pid" 2>/dev/null || true
  local rc=0
  wait "$node_pid" 2>/dev/null || rc=$?
  if [ -e "$RESTART_MARK" ]; then exit "$RESTART_EXIT"; fi
  exit "$rc"
}
trap 'stop_node TERM' TERM
trap 'stop_node INT' INT
rc=0
wait "$node_pid" || rc=$?
if [ -e "$RESTART_MARK" ]; then exit "$RESTART_EXIT"; fi
exit "$rc"
