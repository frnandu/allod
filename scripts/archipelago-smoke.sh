#!/usr/bin/env bash
# Starts an Archipelago image the way the manifest does (read-only root, no capabilities,
# /data volume) on regtest and checks the UI, the signer changes and the bundled services.
# Usage: scripts/archipelago-smoke.sh <image>
set -euo pipefail
image=${1:?usage: archipelago-smoke.sh <image>}
name=archy-allod-smoke-$$
trap 'docker rm -f "$name" >/dev/null 2>&1 || true; docker volume rm "$name" >/dev/null 2>&1 || true' EXIT
fail() { echo "FAIL: $1" >&2; docker logs --tail 60 "$name" >&2 || true; exit 1; }

docker volume create "$name" >/dev/null
# BIP39 test vector standing in for the phrase Archipelago derives for Allod.
words="legal winner thank year wave sausage worth useful legal winner thank year wave sausage worth useful legal winner thank year wave sausage worth title"
# Stand-in for Archipelago's provider: the two lines the image changes.
docker run --rm -i -v "$name:/data" --user 0 --entrypoint sh "$image" -c \
  'cat >/data/nostr-provider.js; chown -R 1000:1000 /data' <<'JS'
(function () { 'use strict';
  var embedded = window !== window.top;
  window.nostr = { embedded: embedded };
})();
JS
docker run -d --name "$name" --read-only --cap-drop ALL --security-opt no-new-privileges \
  --tmpfs /tmp:uid=1000,gid=1000,size=64m -v "$name:/data" --add-host host.containers.internal:127.0.0.1 \
  -e ALLOD_NETWORK=regtest -e LDK_NETWORK=regtest -e BITCOIN_NETWORK=regtest -e ALLOD_GOSSIP_NETWORK=regtest \
  -e ALLOD_ARCHIPELAGO_SETUP_PUBKEYS="$(printf 'ab%.0s' {1..32})" \
  -e ALLOD_ARCHIPELAGO_MNEMONIC="$words" -e ALLOD_ARCHIPELAGO_MNEMONIC_SOURCE=node-seed \
  -p 127.0.0.1::8029 "$image" >/dev/null
url=http://$(docker port "$name" 8029/tcp | head -n1)
for _ in $(seq 60); do info=$(curl -fsS "$url/api/info" 2>/dev/null) && break; sleep 1; done
jq -e '.deployment.platform == "archipelago" and .deployment.archipelago_signer_setup == true
  and .deployment.archipelago_phrase == "node_seed"' <<<"${info:-null}" >/dev/null \
  || fail "unexpected /api/info: ${info:-no answer}"
page=$(curl -fsS "$url/")
grep -q 'src="/nostr-provider.js?v=[^"]*" data-app-id="allod"' <<<"$page" || fail "provider script not injected"
curl -fsSI "$url/" | grep -qi '^content-security-policy:.*frame-src' || fail "signer frame not allowed"
provider=$(curl -fsS "$url/nostr-provider.js")
grep -qF 'window.allodArchipelagoSigner = {' <<<"$provider" || fail "window.nostr is not captured"
grep -qF '!!window.ArchipelagoSigner' <<<"$provider" || fail "embedded check is not changed"
for _ in $(seq 60); do
  logs=$(docker logs "$name" 2>&1)
  grep -q 'archipelago signer: provider checked' <<<"$logs" && checked=1
  docker exec "$name" test -d /data/bitcoin/regtest 2>/dev/null && bitcoin=1
  [ "${checked:-}${bitcoin:-}" = 11 ] && break
  sleep 1
done
[ "${checked:-}" = 1 ] || fail "start.sh did not confirm the signer"
[ "${bitcoin:-}" = 1 ] || fail "bundled bitcoind did not use /data/bitcoin"
[ "$(docker exec "$name" cat /data/allod/secrets/archipelago_mnemonic)" = "$words" ] \
  || fail "Archipelago's phrase is not in the secrets directory"
[ "$(docker exec "$name" stat -c %a /data/allod/secrets/archipelago_mnemonic)" = 600 ] \
  || fail "Archipelago's phrase file is not 0600"
# The services start.sh launches (not start.sh itself, nor this exec: both get the container's env).
docker exec "$name" sh -c 'for p in /proc/[0-9]*; do
    case $(cat "$p/comm" 2>/dev/null) in allod|ldk-server|nginx|bitcoind|allod-gossip) tr "\0" "\n" <"$p/environ";; esac
  done' | grep -q '^ALLOD_ARCHIPELAGO_MNEMONIC=' && fail "a service has the phrase in its environment"
[ "$(docker inspect -f '{{.State.Running}}' "$name")" = true ] || fail "container stopped"
# The gateway tunnel, with throwaway keys and no reachable gateway: wireproxy accepts the
# configuration Allod writes, and status.json names the peer the way Allod looks it up.
peer=$(head -c 32 /dev/urandom | base64)
docker run --rm --read-only --cap-drop ALL --security-opt no-new-privileges \
  --tmpfs /tmp:uid=1000,gid=1000 -e TUNNEL_DIR=/tmp/t -e TUNNEL_INTERVAL_SECS=1 \
  -e KEY="$(head -c 32 /dev/urandom | base64)" -e PEER="$peer" --entrypoint bash "$image" -c '
    mkdir -p /tmp/t
    printf "[Interface]\nPrivateKey = %s\nAddress = 10.9.0.2/24\n\n[Peer]\nPublicKey = %s\nEndpoint = 192.0.2.1:51820\nAllowedIPs = 10.9.0.1/32\n" \
      "$KEY" "$PEER" >/tmp/t/wg0.conf
    archy-allod-tunnel &
    for _ in $(seq 30); do grep -qF "\"$PEER\"" /tmp/t/status.json 2>/dev/null && exit 0; sleep 1; done
    exit 1' || fail "gateway tunnel did not report its peer"
caddy=$(docker exec "$name" caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile 2>&1) \
  || fail "Caddyfile is invalid: $(tail -n 3 <<<"$caddy")"
# Tor: asked for the node's onion service the way Allod asks (a file in the control
# directory), tor publishes its address. Keys are made locally: no Tor network needed.
docker exec "$name" touch /data/tor-control/lightning
for _ in $(seq 60); do
  onion=$(docker exec "$name" cat /data/tor-control/lightning.onion 2>/dev/null) && [ -n "$onion" ] && break
  sleep 1
done
[[ ${onion:-} =~ ^[a-z2-7]{56}\.onion$ ]] || fail "tor did not publish the node's onion address: ${onion:-none}"
echo "archipelago image ok"
