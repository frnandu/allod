#!/usr/bin/env bash
# Home end of the gateway tunnels (SPEC §12.7) for the one-container Archipelago image.
# The container has no NET_ADMIN, so WireGuard runs in userspace (wireproxy) instead of
# images/tunnel/tunnel.sh's kernel interface. Same files in $TUNNEL_DIR: Allod writes
# wg0.conf and `lightning`, this writes status.json. Connections arriving through the
# tunnel go to services of this container: 443 to Caddy, 8089 (routes for shared
# gateways) to nginx, and 9735 to ldk-server while `lightning` exists.
set -u
umask 077
DIR=${TUNNEL_DIR:-/data/tunnel}
CONF=${TUNNEL_PROXY_CONF:-/tmp/wireproxy.conf}
INFO=127.0.0.1:${TUNNEL_INFO_PORT:-8091}
MTU=${TUNNEL_MTU:-1280}
INTERVAL=${TUNNEL_INTERVAL_SECS:-10}
STALE=${TUNNEL_STALE_SECS:-180}
mkdir -p "$DIR/routes"

pid=""
applied=""
rotate_wait=$STALE
restarted_at=0

stop_proxy() {
  [ -n "$pid" ] || return 0
  kill "$pid" 2>/dev/null
  wait "$pid" 2>/dev/null
  pid=""
}
trap 'stop_proxy; exit 0' TERM INT

forward() { printf '\n[TCPServerTunnel]\nListenPort = %s\nTarget = 127.0.0.1:%s\n' "$1" "$2"; }

render() {
  sed "s/^\[Interface\]$/[Interface]\nMTU = $MTU/" "$DIR/wg0.conf"
  forward 443 "${TUNNEL_HTTPS_PORT:-8443}"
  forward 8089 8089
  if [ -s "$DIR/lightning" ]; then forward 9735 9735; fi
}

# wireproxy reports keys in hex; Allod matches them in base64.
b64() { printf %s "$1" | tr a-f A-F | basenc -d --base16 | base64; }

# status.json from wireproxy's /metrics; counts gateways that answered before and stopped.
write_status() {
  local metrics now line key="" handshake=0 rx=0 tx=0 peers=""
  metrics=$(curl -fsS --max-time 5 "http://$INFO/metrics" 2>/dev/null) || return 0
  now=$(date +%s)
  stale=0
  flush() {
    [ -n "$key" ] || return 0
    peers+="${peers:+,}{\"public_key\":\"$(b64 "$key")\",\"latest_handshake\":$handshake,\"rx\":$rx,\"tx\":$tx}"
    if [ "$handshake" -gt 0 ] && [ $((now - handshake)) -gt "$STALE" ]; then stale=$((stale + 1)); fi
  }
  while IFS= read -r line; do
    case $line in
      public_key=*) flush; key=${line#*=}; handshake=0; rx=0; tx=0 ;;
      last_handshake_time_sec=*) handshake=${line#*=} ;;
      rx_bytes=*) rx=${line#*=} ;;
      tx_bytes=*) tx=${line#*=} ;;
    esac
  done <<<"$metrics"
  flush
  printf '{"updated_at":%s,"peers":[%s]}\n' "$now" "$peers" >"$DIR/.status.json" &&
    mv "$DIR/.status.json" "$DIR/status.json"
}

while :; do
  stale=0
  if grep -q '^\[Peer\]' "$DIR/wg0.conf" 2>/dev/null; then
    next=$(render)
    if [ "$next" != "$applied" ] || ! kill -0 "$pid" 2>/dev/null; then
      stop_proxy
      printf '%s\n' "$next" >"$CONF"
      wireproxy -s -c "$CONF" -i "$INFO" &
      pid=$!
      applied=$next
      restarted_at=$(date +%s)
      echo "tunnel: started ($(grep -c '^\[Peer\]' "$CONF") gateways)"
    else
      write_status
    fi
  else
    stop_proxy
    applied=""
  fi
  # A silent gateway may be a dead NAT mapping: restarting takes a new UDP source port.
  # The wait doubles (up to 30 minutes) while it stays silent.
  if [ "$stale" -eq 0 ]; then
    rotate_wait=$STALE
  elif [ $(($(date +%s) - restarted_at)) -ge "$rotate_wait" ]; then
    echo "tunnel: $stale gateway(s) silent for over ${STALE}s: restarting"
    stop_proxy
    applied=""
    rotate_wait=$((rotate_wait * 2))
    [ "$rotate_wait" -le 1800 ] || rotate_wait=1800
  fi
  sleep "$INTERVAL" &
  wait $!
done
