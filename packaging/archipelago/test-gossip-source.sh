#!/usr/bin/env bash
# run.sh's gossip_loop: which Bitcoin node the gossip sidecar asks, and when it restarts.
# Usage: packaging/archipelago/test-gossip-source.sh (needs jq)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
loop=''
# shellcheck disable=SC2317,SC2329 # called by the trap below
cleanup() {
  touch "$tmp/calls.exit"
  [ -z "$loop" ] || kill "$loop" 2>/dev/null || true
  wait || true
  rm -rf "$tmp"
}
trap cleanup EXIT
fail() { echo "FAIL: $*" >&2; cat "$tmp/calls" >&2; exit 1; }

mkdir "$tmp/bin"
cat >"$tmp/bin/allod-gossip" <<'STUB'
#!/usr/bin/env bash
echo "$ALLOD_GOSSIP_BITCOIND_URL $BITCOIND_RPC_USER $BITCOIND_RPC_PASS" >>"$CALLS"
while [ ! -e "$CALLS.exit" ]; do sleep 0.05; done
STUB
chmod +x "$tmp/bin/allod-gossip"
sed -n '/^gossip_loop() {/,/^}/p' "$here/run.sh" >"$tmp/loop.sh"
[ -s "$tmp/loop.sh" ] || { echo "FAIL: no gossip_loop in run.sh" >&2; exit 1; }
# shellcheck disable=SC1091
source "$tmp/loop.sh"

export CALLS=$tmp/calls GOSSIP_CHAIN_REQUEST=$tmp/chain-source.json GOSSIP_WATCH_SECS=0.1
export ALLOD_GOSSIP_BITCOIND_URL=http://default:8332 BITCOIND_RPC_USER=du BITCOIND_RPC_PASS=dp
# shellcheck disable=SC2034 # used by gossip_loop
bin=$tmp/bin
: >"$CALLS"
runs=0
expect() { # what the next start must ask
  runs=$((runs + 1))
  for _ in $(seq 100); do [ "$(wc -l <"$CALLS")" -ge "$runs" ] && break; sleep 0.05; done
  [ "$(wc -l <"$CALLS")" = "$runs" ] || fail "expected start $runs"
  [ "$(tail -n 1 "$CALLS")" = "$1" ] || fail "expected '$1'"
}
choose() { printf '%s' "$1" >"$tmp/next"; mv "$tmp/next" "$GOSSIP_CHAIN_REQUEST"; }

gossip_loop 2>/dev/null & loop=$!
expect 'http://default:8332 du dp'
# shellcheck disable=SC2016 # a literal password
choose '{"kind":"bitcoind","rpc_address":"10.0.0.2:18332","rpc_user":"u","rpc_password":"p$x"}'
# shellcheck disable=SC2016 # a literal password
expect 'http://10.0.0.2:18332 u p$x'
choose '{"kind":"bitcoind","rpc_address":"10.0.0.2:18332","rpc_token":"ab"}'
expect 'http://default:8332 du dp'
choose '{"kind":"esplora","url":"https://example.org"}'
expect 'http://default:8332 du dp'
sleep 0.5
[ "$(wc -l <"$CALLS")" = "$runs" ] || fail "restarted without a change"

touch "$CALLS.exit"
if wait "$loop"; then fail "an unexpected exit must end the loop with an error"; fi
rm "$CALLS.exit"

gossip_loop 2>/dev/null & loop=$!
expect 'http://default:8332 du dp'
kill -TERM "$loop"
wait "$loop" || fail "TERM must stop it cleanly"
loop=''
echo "PASS: gossip sidecar follows the chosen Bitcoin source"
