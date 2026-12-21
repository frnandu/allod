#!/usr/bin/env bash
# Starts and supervises Allod's services. Run by start.sh, from the image or from an update
# installed in the web UI; ALLOD_ROOT is then where that update's files are.
set -euo pipefail
umask 077

root=${ALLOD_ROOT:-}
bin=$root/usr/local/bin

mkdir -p /data/{allod,ldk,gossip,bitcoin,handoff,control,tunnel,caddy,tor,tor-control} /data/allod/secrets
mkdir -p /data/tunnel/routes
mkdir -p /tmp/nginx
chmod 700 /data/allod/secrets

secret_file() {
  local file=$1
  if [ ! -s "$file" ]; then
    local tmp
    tmp=$(mktemp "${file}.XXXXXX")
    openssl rand -hex 32 >"$tmp"
    chmod 600 "$tmp"
    mv -n "$tmp" "$file"
    rm -f "$tmp"
  fi
  cat "$file"
}

# The recovery phrase Archipelago provides for Allod: setup offers it. The source says
# whether it comes from Archipelago's own phrase (node-seed); without it Allod promises
# nothing and has the owner back the words up. Kept as secret files and taken out of the
# environment before anything else starts. An older source goes first, so that it never
# vouches for a newer phrase.
if [ -n "${ALLOD_ARCHIPELAGO_MNEMONIC:-}" ]; then
  rm -f /data/allod/secrets/archipelago_mnemonic_source
  tmp=$(mktemp /data/allod/secrets/archipelago_mnemonic.XXXXXX)
  printf '%s\n' "$ALLOD_ARCHIPELAGO_MNEMONIC" >"$tmp"
  chmod 600 "$tmp"
  mv -f "$tmp" /data/allod/secrets/archipelago_mnemonic
  if [ -n "${ALLOD_ARCHIPELAGO_MNEMONIC_SOURCE:-}" ]; then
    printf '%s\n' "$ALLOD_ARCHIPELAGO_MNEMONIC_SOURCE" >/data/allod/secrets/archipelago_mnemonic_source
  fi
fi
unset ALLOD_ARCHIPELAGO_MNEMONIC ALLOD_ARCHIPELAGO_MNEMONIC_SOURCE

bundled_pass=$(secret_file /data/allod/secrets/archy-bitcoin-rpc)
bundled_ro_pass=$(secret_file /data/allod/secrets/archy-bitcoin-rpc-ro)
chain_file=/data/allod/archipelago-chain-source

# First selection is durable. Never silently replace Lightning's chain source.
if [ ! -s "$chain_file" ]; then
  selected=bundled
  if [ -n "${BITCOIN_RPC_PASS:-}" ] && [ -n "${BITCOIN_HOST:-}" ]; then
    if curl -fsS --connect-timeout 2 --max-time 8 \
      -u "archipelago:$BITCOIN_RPC_PASS" \
      -H 'Content-Type: application/json' \
      --data-binary '{"jsonrpc":"1.0","id":"allod-probe","method":"getblockchaininfo","params":[]}' \
      "http://${BITCOIN_HOST}:8332/" | jq -e '.result.chain == "main"' >/dev/null; then
      selected="external:${BITCOIN_HOST}"
    fi
  fi
  printf '%s\n' "$selected" >"$chain_file"
fi

case "$(cat "$chain_file")" in
  bundled)
    export ALLOD_CHAIN=bundled LDK_CHAIN=bundled
    rpc_address=127.0.0.1:8332
    rpc_user=ldk
    rpc_pass=$bundled_pass
    export ALLOD_BITCOIND_RPC_USER=allod-ro ALLOD_BITCOIND_RPC_PASS="$bundled_ro_pass"
    export BITCOIN_RPC_USER=ldk BITCOIN_RPC_PASS="$bundled_pass"
    export BITCOIN_RO_RPC_USER=allod-ro BITCOIN_RO_RPC_PASS="$bundled_ro_pass"
    ;;
  external:bitcoin-core|external:bitcoin-knots)
    export ALLOD_CHAIN=external-bitcoind LDK_CHAIN=external-bitcoind
    rpc_address="$(cat "$chain_file")"
    rpc_address="${rpc_address#external:}:8332"
    rpc_user=archipelago
    rpc_pass=${BITCOIN_RPC_PASS:-}
    if [ -z "$rpc_pass" ]; then
      echo 'Selected external Bitcoin RPC secret is missing; refusing to switch chain source' >&2
      exit 1
    fi
    export ALLOD_BITCOIND_RPC_USER="$rpc_user" ALLOD_BITCOIND_RPC_PASS="$rpc_pass"
    export ALLOD_STANDBY_BITCOIND_RPC_ADDRESS=127.0.0.1:8332
    export ALLOD_STANDBY_BITCOIND_RPC_USER=ldk ALLOD_STANDBY_BITCOIND_RPC_PASS="$bundled_pass"
    ;;
  *) echo 'Invalid saved chain source' >&2; exit 1 ;;
esac

export LDK_BITCOIND_RPC_ADDRESS="$rpc_address" LDK_BITCOIND_RPC_USER="$rpc_user" LDK_BITCOIND_RPC_PASS="$rpc_pass"
export ALLOD_BITCOIND_RPC_URL="http://$rpc_address"
export ALLOD_GOSSIP_BITCOIND_URL="http://$rpc_address"
export BITCOIND_RPC_USER="$rpc_user" BITCOIND_RPC_PASS="$rpc_pass"
export LDK_DATA_DIR=/data/ldk ALLOD_GOSSIP_DATA_DIR=/data/gossip

children=()
helpers=()
# shellcheck disable=SC2317,SC2329 # called by the trap below
stop() {
  trap - TERM INT EXIT
  for pid in "${children[@]}" "${helpers[@]}"; do kill -TERM "$pid" 2>/dev/null || true; done
  wait || true
}
trap stop TERM INT EXIT

bitcoin_loop() {
  if [ "$ALLOD_CHAIN" = external-bitcoind ]; then
    while [ ! -e /control/bitcoind-enabled ]; do sleep 5; done
  fi
  while true; do
    BITCOIN_RPC_USER=ldk BITCOIN_RPC_PASS="$bundled_pass" \
      BITCOIN_RO_RPC_USER=allod-ro BITCOIN_RO_RPC_PASS="$bundled_ro_pass" \
      "$bin/bitcoind-entrypoint.sh" &
    local child=$!
    trap 'kill -TERM "$child" 2>/dev/null || true; wait "$child" || true; exit 0' TERM INT
    wait "$child" || true
    sleep 5
  done
}

ldk_loop() {
  while true; do
    "$bin/ldk-entrypoint.sh" &
    local child=$!
    trap 'kill -TERM "$child" 2>/dev/null || true; wait "$child" || true; exit 0' TERM INT
    wait "$child" || true
    sleep 5
  done
}

# The gossip sidecar checks channels against the Bitcoin node Lightning uses: the one chosen
# in Settings > Bitcoin (chain-source.json, as ldk-entrypoint.sh reads it), else the default
# above. It cannot ask an Esplora server or a node that takes a token: the default then too.
# A new choice restarts it. Any other exit ends the package, as for the other core services.
gossip_loop() {
  local request=${GOSSIP_CHAIN_REQUEST:-/data/handoff/chain-source.json} sum child
  while true; do
    sum=$(cksum 2>/dev/null <"$request" || true)
    (
      trap - TERM INT EXIT
      req() { jq -r --arg k "$1" '.[$k] // empty' "$request" 2>/dev/null || true; }
      if [ "$(req kind)" = bitcoind ] && [ -n "$(req rpc_address)" ] &&
        [ -n "$(req rpc_user)" ] && [ -n "$(req rpc_password)" ]; then
        ALLOD_GOSSIP_BITCOIND_URL="http://$(req rpc_address)"
        BITCOIND_RPC_USER=$(req rpc_user)
        BITCOIND_RPC_PASS=$(req rpc_password)
      fi
      # The allod-gossip image's malloc settings (images/allod.Dockerfile): this image does
      # not inherit its ENV, and they would not suit the other services.
      export MALLOC_ARENA_MAX=1 MALLOC_MMAP_THRESHOLD_=131072 MALLOC_TRIM_THRESHOLD_=131072
      exec "$bin/allod-gossip"
    ) &
    child=$!
    trap 'kill -TERM "$child" 2>/dev/null || true; wait "$child" || true; exit 0' TERM INT
    while [ "$(cksum 2>/dev/null <"$request" || true)" = "$sum" ]; do
      kill -0 "$child" 2>/dev/null || { wait "$child" || true; return 1; }
      sleep "${GOSSIP_WATCH_SECS:-5}" &
      wait "$!" || true
    done
    echo 'gossip: the Bitcoin source changed, restarting' >&2
    kill -TERM "$child" 2>/dev/null || true
    wait "$child" || true
  done
}

# Archipelago's signer works through nginx's changes to its script (signer-rewrite.conf). An
# Archipelago update that changes the script would undo them silently: say so in the log.
# Never stops the wallet, other signers keep working.
check_signer() {
  local body try
  for try in $(seq 60); do
    body=$(curl -fsS --max-time 5 http://127.0.0.1:8029/nostr-provider.js 2>/dev/null) && [ -n "$body" ] && break
    sleep 5
  done
  if [ -z "${body:-}" ]; then
    echo "ERROR archipelago signer: nostr-provider.js is not available after $try tries" >&2
    return
  fi
  case "$body" in *'window.allodArchipelagoSigner = {'*) ;; *)
    echo 'ERROR archipelago signer: provider changed, window.nostr is no longer captured (signer-rewrite.conf)' >&2 ;;
  esac
  case "$body" in *'window !== window.top && !!window.ArchipelagoSigner'*) echo 'archipelago signer: provider checked' ;; *)
    echo 'ERROR archipelago signer: provider changed, sign-in inside the dashboard may use the node key (signer-rewrite.conf)' >&2 ;;
  esac
}

# Own domains through a gateway. Restarted on their own: neither may stop the wallet.
caddy_loop() {
  while true; do
    XDG_DATA_HOME=/data/caddy XDG_CONFIG_HOME=/tmp/caddy \
      "$bin/caddy" run --config "$root/etc/caddy/Caddyfile" --adapter caddyfile &
    local child=$!
    trap 'kill -TERM "$child" 2>/dev/null || true; wait "$child" || true; exit 0' TERM INT
    wait "$child" || true
    sleep 5
  done
}

# Tor: the SOCKS proxy for onion peers and, while Settings > Lightning > Connectivity has
# Tor on, the node's onion service (the Compose stack's tor-proxy service).
tor_loop() {
  while true; do
    TOR_DATA=/data/tor TOR_SOCKS=127.0.0.1:9050 TOR_CONTROL_DIR=/data/tor-control \
      TOR_WEB_TARGET=none TOR_LIGHTNING_TARGET=none TOR_NODE_TARGET=127.0.0.1:9735 \
      "$bin/tor-entrypoint.sh" &
    local child=$!
    trap 'kill -TERM "$child" 2>/dev/null || true; wait "$child" || true; exit 0' TERM INT
    wait "$child" || true
    sleep 5
  done
}

bitcoin_loop & children+=("$!")
tor_loop & children+=("$!")
caddy_loop & children+=("$!")
"$bin/archy-allod-tunnel" & children+=("$!")
gossip_loop & children+=("$!")
ldk_loop & children+=("$!")
nginx -c "$root/etc/nginx/nginx.conf" -g 'daemon off;' & children+=("$!")
check_signer & helpers+=("$!")
"$bin/allod" serve & allod=$!
children+=("$allod")

# A core service exiting unexpectedly stops the package; Archipelago restarts it. Allod
# exits with 75 to have start.sh start again, with the update it downloaded.
status=0
wait -n -p ended "${children[@]}" || status=$?
if [ "${ended:-}" = "$allod" ] && [ "$status" = 75 ]; then exit 75; fi
exit 1
