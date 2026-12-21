#!/usr/bin/env bash
# Updates a running Archipelago container the way the web UI does (packaging/archipelago,
# crates/allod-core/src/self_update.rs), against releases signed with a throwaway key and
# served from this machine: a wallet on regtest goes from 0.9.0 to 0.9.1 in the same
# container, changed files are put back, and a release that needs a newer image is refused.
# Needs docker, jq, python3 and nak (https://github.com/fiatjaf/nak).
# Usage: scripts/archipelago-update-test.sh <image>
set -euo pipefail
image=${1:?usage: archipelago-update-test.sh <image>}
name=archy-allod-update-$$
work=$(mktemp -d)
pids=()
cleanup() {
  [ ${#pids[@]} = 0 ] || kill "${pids[@]}" 2>/dev/null || true
  docker rm -f "$name" >/dev/null 2>&1 || true
  docker volume rm "$name" >/dev/null 2>&1 || true
  docker image rm "$name:0.9.0" "$name:0.9.1" "$name:0.9.2" >/dev/null 2>&1 || true
  docker network rm "$name" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT
fail() { echo "FAIL: $1" >&2; docker logs --tail 80 "$name" >&2 || true; exit 1; }
ok() { echo "ok: $1"; }

# --- three versions of the image ----------------------------------------------------------
version_image() { # version, needs, what the version adds
  docker build -q -t "$name:$1" - >/dev/null <<DOCKER
FROM $image
USER 0
RUN echo "$1" >/usr/local/share/allod/test-version && echo "ALLOD_TEST_DEFAULT=$1" >>/usr/local/share/allod/image-env
USER 1000:1000
LABEL me.allod.self-update.needs=$2
ENV ALLOD_BUILD_VERSION=$1
DOCKER
}
version_image 0.9.0 1; version_image 0.9.1 1; version_image 0.9.2 2

# --- registry, Blossom and relay ----------------------------------------------------------
blobs=$work/blobs
mkdir "$blobs"
put() { local sha; sha=$(sha256sum "$1" | cut -d' ' -f1); mv "$1" "$blobs/$sha"; echo "$sha"; }
publisher=$(nak key generate)
pubkey=$(nak key public "$publisher")
: >"$work/events"
release() { # version, created_at
  local dir=$work/save-$1 manifest index asset
  mkdir "$dir"
  docker save "$name:$1" | tar -x -C "$dir"
  cp -n "$dir"/blobs/sha256/* "$blobs/"
  manifest=$(jq -r '.manifests[0].digest' "$dir/index.json")
  # The containerd image store saves an index of its own around the image.
  if jq -e '.manifests' "$dir/blobs/sha256/${manifest#sha256:}" >/dev/null; then
    manifest=$(jq -r '[.manifests[] | select(.platform.os == "linux")][0].digest' "$dir/blobs/sha256/${manifest#sha256:}")
  fi
  jq -n --arg d "$manifest" --arg a "$(docker version -f '{{.Server.Arch}}')" \
    '{schemaVersion: 2, manifests: [{digest: $d, platform: {os: "linux", architecture: $a}}]}' >"$work/index"
  index=$(put "$work/index")
  printf 'app:\n  container:\n    image: docker.io/allodme/allod-archipelago:%s@sha256:%s\n' "$1" "$index" >"$work/manifest"
  asset=$(nak event -q --sec "$publisher" -k 3063 -c '' -t "x=$(put "$work/manifest")" \
    -t filename=allod-archipelago-manifest.yml --ts "$2")
  nak event -q --sec "$publisher" -k 30063 -c "- Change of $1" -d "allod@$1" -t "a=32267:$pubkey:allod" \
    -t "version=$1" -t c=main -e "$(jq -r .id <<<"$asset")" --ts "$2" >>"$work/events"
  echo "$asset" >>"$work/events"
  rm -r "$dir"
}
now=$(date +%s)
release 0.9.0 $((now - 300)); release 0.9.1 $((now - 200))
cp "$work/events" "$work/events-1"; release 0.9.2 $((now - 100))

docker network create "$name" >/dev/null
host=$(docker network inspect -f '{{(index .IPAM.Config 0).Gateway}}' "$name")
cat >"$work/serve.py" <<'PY'
import http.server, os, re, sys
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        path = os.path.join(sys.argv[2], re.split("[:/]", self.path)[-1])
        if not os.path.isfile(path):
            return self.send_error(404)
        self.send_response(200)
        self.send_header("Content-Length", str(os.path.getsize(path)))
        self.end_headers()
        with open(path, "rb") as f:
            while chunk := f.read(1 << 20):
                self.wfile.write(chunk)
    def log_message(self, *a): pass
s = http.server.ThreadingHTTPServer((sys.argv[1], 0), H)
print(s.server_port, flush=True)
s.serve_forever()
PY
python3 -I "$work/serve.py" "$host" "$blobs" >"$work/port" & pids+=("$!")
relay() { # events file
  [ -z "${relay_pid:-}" ] || { kill "$relay_pid"; wait "$relay_pid" 2>/dev/null || true; }
  nak serve --hostname "$host" --port "$relay_port" --events "$1" >"$work/relay.log" 2>&1 & relay_pid=$!
  pids+=("$relay_pid")
}
relay_port=$((20000 + RANDOM % 10000))
relay "$work/events-1"
for _ in $(seq 50); do [ -s "$work/port" ] && break; sleep 0.1; done
http="http://$host:$(cat "$work/port")"

# --- the container, as Archipelago runs it ------------------------------------------------
docker volume create "$name" >/dev/null
docker run --rm -v "$name:/data" --user 0 --entrypoint chown "$image" 1000:1000 /data
docker run -d --name "$name" --network "$name" --read-only --cap-drop ALL --security-opt no-new-privileges \
  --tmpfs /tmp:uid=1000,gid=1000,size=64m -v "$name:/data" --add-host host.containers.internal:127.0.0.1 \
  -e ALLOD_NETWORK=regtest -e LDK_NETWORK=regtest -e BITCOIN_NETWORK=regtest -e ALLOD_GOSSIP_NETWORK=regtest \
  -e ALLOD_RELEASE_PUBLISHER="$pubkey" -e ALLOD_RELEASE_RELAYS="ws://$host:$relay_port" \
  -e ALLOD_RELEASE_BLOSSOM="$http" -e ALLOD_RELEASE_REGISTRY="$http" \
  -p 127.0.0.1::8029 "$name:0.9.0" >/dev/null
find_url() { url=http://$(docker port "$name" 8029/tcp | head -n1); }
find_url
running() { curl -fsS -m 3 "$url/api/info" 2>/dev/null | jq -r .version; }
wait_version() { for _ in $(seq "${2:-60}"); do [ "$(running)" = "$1" ] && return; sleep 1; done; fail "version $1 is not running"; }
wait_version 0.9.0

owner=$(nak key generate)
docker exec "$name" allod setup --owner "$(nak key public "$owner")" >/dev/null || fail "setup"
signed() { # method, path, body, extra curl arguments
  local event
  event=$(nak event -q --sec "$owner" -k 27235 -c '' -t "u=$url$2" -t "method=$1" \
    -t "payload=$(printf %s "$3" | sha256sum | cut -d' ' -f1)")
  curl -sS -X "$1" "$url$2" -H "Authorization: Nostr $(printf %s "$event" | base64 -w0)" \
    -H 'Content-Type: application/json' -d "$3" "${@:4}"
}
login() {
  token=$(signed POST /api/auth/login "$(curl -fsS "$url/api/auth/challenge" | jq -c '{challenge}')" | jq -r .token)
  [ "${token:-null}" != null ] || fail "sign-in"
}
get() { curl -fsS "$url$1" -H "Authorization: Bearer $token"; }
node_id() {
  for _ in $(seq 60); do
    id=$(get /api/node 2>/dev/null | jq -r '.node_id // .pubkey // empty') && [ -n "$id" ] && return
    sleep 1
  done
  fail "the Lightning node does not run"
}
start_update() { signed POST /api/update "{\"version\":\"$1\"}" -H "X-Allod-Session: $token" -o /dev/null -w '%{http_code}'; }
login; node_id; before=$id
status=$(get /api/update)
jq -e '.can_install and .newer == "0.9.1" and .seen == "0.9.0" and (.releases | map(.version)) == ["0.9.1", "0.9.0"]' \
  <<<"$status" >/dev/null || fail "unexpected /api/update: $status"
ok "a set-up node on 0.9.0 sees 0.9.1"

[ "$(start_update 0.9.0)" = 400 ] || fail "the same version was accepted"
[ "$(start_update 0.9.1)" = 202 ] || fail "the update did not start: $(get /api/update)"
wait_version 0.9.1 90
[ "$(docker inspect -f '{{.RestartCount}} {{.State.Running}}' "$name")" = "0 true" ] || fail "the container stopped"
login; node_id
[ "$id" = "$before" ] || fail "another Lightning node: $before, now $id"
[ "$(get /api/update | jq -r .seen)" = 0.9.0 ] || fail "What's new is not due"
root=/data/releases/current/root
in_services() { # which programs run from where, and with what environment
  docker exec "$name" bash -c 'for p in /proc/[0-9]*; do
      case $(cat "$p/comm" 2>/dev/null) in allod|ldk-server|bitcoind|allod-gossip)
        echo "$(readlink "$p/exe") $(tr "\0" "\n" <"$p/environ" | grep ^ALLOD_TEST_DEFAULT=)";; esac
    done' | grep -v 'self-update' | sort -u
}
services=$(in_services)
for p in allod ldk-server bitcoind allod-gossip; do
  grep -qxF "$root/usr/local/bin/$p ALLOD_TEST_DEFAULT=0.9.1" <<<"$services" || fail "$p is not the new one: $services"
done
ok "0.9.1 runs in the same container with the same wallet"

# --- a damaged update is repaired ---------------------------------------------------------
docker exec "$name" sh -c "echo evil >$root/usr/local/share/allod/test-version; echo evil >$root/usr/local/bin/curl"
docker restart -t 60 "$name" >/dev/null
find_url; wait_version 0.9.1
[ "$(docker exec "$name" cat $root/usr/local/share/allod/test-version)" = 0.9.1 ] || fail "a changed file was kept"
docker exec "$name" test ! -e $root/usr/local/bin/curl || fail "a planted program was kept"
login; node_id
ok "changed and planted files are gone after a restart"

# --- a release this image cannot run ------------------------------------------------------
relay "$work/events"
sleep 1
[ "$(start_update 0.9.2)" = 202 ] || fail "0.9.2 did not start"
for _ in $(seq 60); do status=$(get /api/update); [ "$(jq -r .state <<<"$status")" = failed ] && break; sleep 1; done
jq -e '.state == "failed" and (.message | test("app store"))' <<<"$status" >/dev/null || fail "0.9.2 was not refused: $status"
[ "$(running)" = 0.9.1 ] || fail "0.9.1 stopped"
ok "a release that needs a newer image is refused, 0.9.1 goes on"

# --- stopping ------------------------------------------------------------------------------
begin=$(date +%s)
docker stop -t 90 "$name" >/dev/null
took=$(($(date +%s) - begin))
[ "$took" -lt 80 ] || fail "stopping took $took s"
ok "stops in $took s"
