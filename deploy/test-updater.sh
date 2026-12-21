#!/bin/sh
# updater.sh against a stand-in `docker`: no container is started, and the "release" is a
# small install.sh written here.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
T=$(mktemp -d)
loop=
trap '[ -z "$loop" ] || kill "$loop" 2>/dev/null || true; rm -rf "$T"' EXIT
fail() { echo "FAIL: $*" >&2; cat "$T/service.log" "$T/calls" >&2 2>/dev/null || true; exit 1; }

mkdir -p "$T/bin" "$T/stack" "$T/request" "$T/status"
cp "$here/updater.sh" "$T/stack/updater.sh"
cat >"$T/bin/docker" <<'FAKE'
#!/bin/sh
echo "$*" >>"$T/calls"
job="$T/job"
case "$1 $2" in
  'version '*) [ ! -e "$T/no-docker" ] ;;
  'inspect -f')
    case $3 in
      *State.Status*) [ -e "$job" ] || exit 1
        if [ -s "$job.exit" ]; then echo "exited $(cat "$job.exit")"; else echo 'running 0'; fi ;;
      *working_dir*) echo "$T/stack" ;;
      *config_files*) cat "$T/config_files" ;;
      *config-hash*) cat "$T/ldk-hash" ;;
      *compose.project*) echo allod ;;
      *.Image*) echo sha256:image ;;
      *Mounts*) echo /somewhere ;;
    esac ;;
  'run --rm')
    case $* in
      *'--entrypoint stat'*) echo 1000:1000 ;;
      *'release fetch'*)
        [ ! -e "$T/no-release" ] || { echo 'error: no signed release' >&2; exit 1; }
        cp "$T/install.sh" "$T/stack/.update/new/install.sh" ;;
    esac ;;
  'run -d')
    while [ "$1" != job ]; do shift; done
    shift
    : >"$job"; rm -f "$job.exit"
    [ ! -e "$T/hang" ] || exit 0
    (cd "$T/stack" && sh ./updater.sh job "$@" >"$job.log" 2>&1; echo $? >"$job.exit") & ;;
  'logs '*) cat "$job.log" 2>/dev/null ;;
  'rm -f') rm -f "$job" "$job.exit" ;;
  'compose ps') echo container ;;
  'compose config') case $* in *--services*) printf 'allod\nldk-server\nbitcoind\n' ;; *) echo 'ldk-server new' ;; esac ;;
  'compose pull') [ ! -e "$T/no-pull" ] ;;
  'compose up') [ ! -e "$T/no-up" ] ;;
esac
FAKE
cat >"$T/install.sh" <<'NEW'
#!/bin/sh
echo "$*" >"$T/install-args"
echo "stack of $5" >compose.yaml
sed -i "s/^ALLOD_VERSION=.*/ALLOD_VERSION=$5/" .env
NEW
chmod +x "$T/bin/docker"
export T PATH="$T/bin:$PATH" UPDATER_REQUEST_DIR="$T/request" UPDATER_STATUS_DIR="$T/status" \
  UPDATER_SELF="$T/stack/updater.sh" UPDATER_INTERVAL=0.1

reset() {
  echo 'stack of 0.9.0' >"$T/stack/compose.yaml"
  printf 'SECRET=keep\nALLOD_VERSION=0.9.0\n' >"$T/stack/.env"
  echo "$T/stack/compose.yaml" >"$T/config_files"
  echo old >"$T/ldk-hash"
  rm -f "$T"/no-* "$T/hang" "$T/install-args" "$T/calls" "$T/job"*
}
n=0
ask() { n=$((n + 1)); line="$1 $n${2:+ $2}"; echo "$line" >"$T/request/request"; }
state() { sed -n "s/^$1=//p" "$T/status/status" 2>/dev/null; }
# until_state STATE: the service answered this request with STATE.
until_state() {
  for _ in $(seq 100); do
    [ "$(state request)" = "$line" ] && [ "$(state state)" = "$1" ] && return
    sleep 0.1
  done
  fail "$line: state $(state state) ($(state message)), not $1"
}
installed() { sed -n 's/^ALLOD_VERSION=//p' "$T/stack/.env"; }
start() { sh "$T/stack/updater.sh" >>"$T/service.log" 2>&1 & loop=$!; }

reset; start
ask 0.9.1; until_state 'done'
[ "$(installed)" = 0.9.1 ] || fail "0.9.1 is not installed"
[ "$(cat "$T/install-args")" = "--dir $T/stack --non-interactive --version 0.9.1" ] || fail "installer: $(cat "$T/install-args")"
grep -q -- '--channel main --version 0.9.1 --file install.sh' "$T/calls" || fail "not the signed release"
grep '^compose' "$T/calls" | tr '\n' ';' | grep -q 'compose config --services;compose pull -q allod;compose pull -q ldk-server;compose pull -q bitcoind;compose up -d;' || fail "pull each, then up"
grep -q -- "run -d .*--user 1000:1000" "$T/calls" || fail "the job does not run as the owner of the files"
[ ! -e "$T/stack/.update" ] || fail "temporary files were left"
[ -e "$T/status/alive" ] || fail "does not say that it runs"
grep -q SECRET=keep "$T/stack/.env" || fail ".env was lost"

# Only newer releases, and nothing that is not a version.
reset
ask 0.8.9; until_state failed
state message | grep -q 'not newer' || fail "older: $(state message)"
ask 0.10.0; until_state 'done' # by number, not by letter
# shellcheck disable=SC2016 # meant literally
for bad in '1.0' '1.0.0.0' '.1.0' '1..0'; do ask "$bad"; until_state failed; done
before=$(state request)
# shellcheck disable=SC2016
for bad in '$(id)' '0.9.9;id' '--help' '0.9.9-rc1' '../../x' '0.9.9 1 keepx' '0.9.9 keep keep'; do ask "$bad"; done
sleep 0.5
[ "$(state request)" = "$before" ] || fail "took up $(state request)"

# Failures before the switch leave the old stack's files.
for what in no-release no-pull; do
  reset; : >"$T/$what"
  ask 0.9.1; until_state failed
  state message | grep -q 'Nothing was changed' || fail "$what: $(state message)"
  [ "$(installed) $(cat "$T/stack/compose.yaml")" = '0.9.0 stack of 0.9.0' ] || fail "$what: files changed"
  grep -q '^compose up' "$T/calls" && fail "$what: started anyway"
done
# After it there is no way back: say what to do.
reset; : >"$T/no-up"
ask 0.9.1; until_state failed
state message | grep -q 'docker compose up -d' || fail "no-up: $(state message)"
[ "$(installed)" = 0.9.1 ] || fail "no-up: went back"
# The same version again only finishes the last steps.
reset; sed -i s/0.9.0/0.9.1/ "$T/stack/.env"
ask 0.9.1; until_state 'done'
[ ! -e "$T/install-args" ] || fail "installed the same version again"

# Payments in flight: only if the Lightning node keeps running.
reset
ask 0.9.1 keep; until_state lightning
[ "$(installed) $(cat "$T/stack/compose.yaml")" = '0.9.0 stack of 0.9.0' ] || fail "keep: files changed"
grep -q '^compose up' "$T/calls" && fail "keep: restarted ldk-server"
echo new >"$T/ldk-hash" # the same settings and image as the container's
ask 0.9.1 keep; until_state 'done'
reset
ask 0.9.1; until_state 'done' # allowed

# Other Compose files: by hand.
reset; echo "$T/stack/compose.yaml,$T/stack/mine.yaml" >"$T/config_files"
ask 0.9.1; until_state failed
state message | grep -q 'other Compose files' || fail "files: $(state message)"

# The service is replaced during the update; a new one takes over. A lost job is a failure.
reset; : >"$T/hang"
ask 0.9.1; until_state working
kill "$loop"; wait "$loop" 2>/dev/null || true
start; sleep 0.5; until_state working
# How far it is, from what the job prints.
until_progress() { # PERCENT TEXT
  for _ in $(seq 50); do
    [ "$(state progress)|$(state message)" != "$1|$2" ] || return 0
    sleep 0.1
  done
  fail "progress: $(state progress)|$(state message), wanted $1|$2"
}
until_progress 3 'Downloading the signed release'
printf 'allod-stack-0.9.1.tar.gz: OK\n' >"$T/job.log"; until_progress 8 'Checking the images'
printf '  [3/7] allod-ldk-server ok\n' >>"$T/job.log"; until_progress 25 'Checking the images (3 of 7)'
printf '@pull 0 4\n@pull 2 4\n' >>"$T/job.log"; until_progress 70 'Downloading the images (2 of 4)'
echo '@state restarting' >"$T/job.log"; until_state restarting
echo 0 >"$T/job.exit"; until_state 'done'
ask 0.9.1; until_state working
for _ in $(seq 50); do [ ! -e "$T/job" ] || break; sleep 0.1; done
rm "$T/job"; until_state failed

# Without Docker it does not say that it can update.
: >"$T/no-docker"; sleep 0.4; rm "$T/status/alive"; sleep 0.4
[ ! -e "$T/status/alive" ] || fail "alive without Docker"

# Its own file changed: ends, for Docker to start the new one.
rm "$T/no-docker"; echo '# new' >>"$T/stack/updater.sh"
for _ in $(seq 50); do kill -0 "$loop" 2>/dev/null || break; sleep 0.1; done
kill -0 "$loop" 2>/dev/null && fail "still runs the old script"
loop=
echo "PASS: updates from the web UI (updater.sh)"
