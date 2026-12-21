#!/bin/sh
# Updates this stack when its owner asks for it in the web UI (Compose profile "updates").
#
# This container can use Docker, which makes it root on the host; Allod cannot. Allod only
# leaves a version number in /updater/request, which is read-only here, and reads
# /updater/status, which is read-only there. Whatever Allod asks for, the only thing that
# happens is what the owner would do by hand: run the install.sh of a newer Allod release,
# signed by the release key, then `docker compose pull` and `up -d`.
#
#   updater.sh            waits for requests (the service)
#   updater.sh job VER    one update, in a container of its own: Compose replaces this
#                         service too on the way
#
# An update overwrites this file while it runs: everything is in functions, and the last
# line both calls them and exits, so that the shell never reads on.
set -u

REQUEST=${UPDATER_REQUEST_DIR:-/updater/request}
STATUS=${UPDATER_STATUS_DIR:-/updater/status}
SOCK=/var/run/docker.sock
SELF=${UPDATER_SELF:-/updater.sh}
# Exit code of a job that stopped because ldk-server would restart.
NEEDS_LIGHTNING=3
# What install.sh writes.
FILES="compose.yaml Caddyfile litestream.yml updater.sh .env.example .env"

say() { printf '%s\n' "$*" >&2; }

# plain VER: X.Y.Z and nothing else (nightly builds have no order).
plain() {
  case $1 in ''|*[!0-9.]*|.*|*.|*..*|*.*.*.*) return 1 ;; *.*.*) return 0 ;; *) return 1 ;; esac
}
# newer A B: A is a later release than B.
newer() {
  plain "$1" && plain "$2" && [ "$1" != "$2" ] || return 1
  [ "$(printf '%s\n%s\n' "$1" "$2" | sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1)" = "$1" ]
}

# --- the service ---------------------------------------------------------------------------

field() { sed -n "s/^$1=//p" "$STATUS/status" 2>/dev/null | head -n 1; }

# put STATE MESSAGE [PERCENT]: tells Allod how far the request $line is.
put() {
  printf 'request=%s\nstate=%s\nmessage=%s\nprogress=%s\n' "$line" "$1" "$2" "${3:-}" >"$STATUS/status.new" \
    && mv -f "$STATUS/status.new" "$STATUS/status"
}

# how_far LOG: "PERCENT TEXT" of an update, from what the job printed: its own `@pull DONE
# TOTAL` lines while the images come down, the installer's `[DONE/TOTAL]` lines while it
# checks them on the registries, and before that only whether the release arrived.
how_far() {
  _p=$(printf '%s\n' "$1" | sed -n 's/^@pull \([0-9]*\) \([0-9]*\)$/\1 \2/p' | tail -n 1)
  if [ -n "$_p" ]; then
    read -r _n _m <<EOP
$_p
EOP
    [ "$_m" -gt 0 ] || { _n=0; _m=1; }
    echo "$((45 + 50 * _n / _m)) Downloading the images ($_n of $_m)"; return
  fi
  _p=$(printf '%s\n' "$1" | sed -n 's/^ *\[\([0-9]*\)\/\([0-9]*\)\] .*/\1 \2/p' | tail -n 1)
  if [ -n "$_p" ]; then
    read -r _n _m <<EOP
$_p
EOP
    [ "$_m" -gt 0 ] || { _n=0; _m=1; }
    echo "$((10 + 35 * _n / _m)) Checking the images ($_n of $_m)"; return
  fi
  case $1 in
    *'tar.gz: OK'*) echo '8 Checking the images' ;;
    *) echo '3 Downloading the signed release' ;;
  esac
}

mine() { docker inspect -f "$1" "$(hostname)"; }
mounted() { mine "{{range .Mounts}}{{if eq .Destination \"$1\"}}{{.Source}}{{end}}{{end}}"; }

start_job() { # version, and "keep" when ldk-server may not restart
  dir=$(mine '{{index .Config.Labels "com.docker.compose.project.working_dir"}}')
  used=$(mine '{{index .Config.Labels "com.docker.compose.project.config_files"}}')
  image=$(mine '{{.Image}}')
  case $dir in /*) ;; *) say "cannot tell where this stack lives"; return 1 ;; esac
  # `docker compose up` in the directory must mean the same files as now.
  case $used in
    "$dir/compose.yaml"|"$dir/compose.yaml,$dir/compose.override.yaml"|"$dir/compose.yaml,$dir/compose.override.yml") ;;
    *) say "error: this stack was started with other Compose files ($used): update it by hand"; return 1 ;;
  esac
  # The files stay their owner's.
  owner=$(docker run --rm -v "$dir:$dir:ro" --entrypoint stat "$image" -c %u:%g "$dir/.env") || return 1
  # The directory has the same path inside, as Compose and install.sh need; TMPDIR is in it
  # because install.sh has Docker mount its temporary files.
  docker run -d --name "$job" --user "$owner" --group-add "$(stat -c %g "$SOCK")" \
    --security-opt no-new-privileges -e HOME=/tmp -e TMPDIR="$dir/.update" \
    -v "$(mounted "$SOCK"):$SOCK" -v "$dir:$dir" -v "$(mounted "$SELF"):$SELF:ro" -w "$dir" \
    --entrypoint sh "$image" "$SELF" job "$@" >/dev/null
}

tick() {
  now=$(docker inspect -f '{{.State.Status}} {{.State.ExitCode}}' "$job" 2>/dev/null) || now=
  if [ -n "$now" ]; then
    line=$(field request)
    case $now in
      exited*|dead*)
        docker logs "$job" >&2 2>&1
        why=$(docker logs "$job" 2>&1 | sed -n 's/^error: //p' | tail -n 1)
        case $now in
          'exited 0') put 'done' '' ;;
          "exited $NEEDS_LIGHTNING") put lightning '' ;;
          *) put failed "${why:-The update stopped before it was done.}" ;;
        esac
        docker rm -f "$job" >/dev/null 2>&1 ;;
      *)
        log=$(docker logs "$job" 2>&1)
        step=$(printf '%s\n' "$log" | sed -n 's/^@state //p' | tail -n 1)
        if [ "${step:-working}" != working ]; then
          [ "$step" = "$(field state)" ] || put "$step" ''
        else
          far=$(how_far "$log")
          [ "working ${far%% *} ${far#* }" = "$(field state) $(field progress) $(field message)" ] \
            || put working "${far#* }" "${far%% *}"
        fi ;;
    esac
    return
  fi
  case $(field state) in
    working|restarting)
      line=$(field request)
      put failed 'The update was interrupted.'
      return ;;
  esac

  # "VERSION NUMBER [keep]"; the number only tells one request from the next.
  line=$(head -c 100 "$REQUEST/request" 2>/dev/null | head -n 1)
  case ${line% keep} in ''|*[!0-9.\ ]*) return ;; esac
  case $line in *' keep') keep=keep ;; *) keep= ;; esac
  [ "$line" != "$(field request)" ] || return
  version=${line%% *}
  plain "$version" || { put failed 'Not a release version.'; return; }
  put working ''
  say "update to $version requested"
  if ! why=$(start_job "$version" ${keep:+"$keep"} 2>&1); then
    say "$why"
    why=$(printf '%s\n' "$why" | sed -n 's/^error: //p' | tail -n 1)
    docker rm -f "$job" >/dev/null 2>&1
    put failed "${why:-The update could not be started; see: docker compose logs updater}"
  fi
}

watch() {
  trap 'exit 0' TERM INT
  umask 022
  job=
  before=$(cksum <"$SELF")
  while :; do
    # Without an answer from Docker nothing here is true: Allod then offers no update.
    if docker version >/dev/null 2>&1; then
      [ -n "$job" ] || job=$(mine '{{index .Config.Labels "com.docker.compose.project"}}')-update
      tick
      touch "$STATUS/alive"
    fi
    # An update brought a new version of this file: Docker starts it.
    [ "$(cksum <"$SELF")" = "$before" ] || exit 0
    sleep "${UPDATER_INTERVAL:-3}" &
    wait $!
  done
}

# --- one update ------------------------------------------------------------------------------

die() { say "error: $*"; exit 1; }

# shellcheck disable=SC2317,SC2329 # called by the trap in job
restore() {
  status=$?
  if [ "$status" != 0 ] && [ -z "$switched" ] && [ -d .update/old ]; then
    for f in $FILES; do [ ! -f ".update/old/$f" ] || cat ".update/old/$f" >"$f"; done
  fi
  rm -rf .update
  exit "$status"
}

# The new release's stack files, written by its own install.sh.
fetch_files() { # version
  # The running Allod image has the release key and checks what it downloads against it.
  container=$(docker compose ps -aq allod | head -n 1)
  image=$(docker inspect -f '{{.Image}}' "$container") || die "Allod's container was not found."
  docker run --rm --user "$(id -u):$(id -g)" -v "$PWD/.update/new:/out" "$image" \
    release fetch --channel main --version "$1" --file install.sh --out /out \
    || die "The signed release $1 could not be downloaded. Nothing was changed."
  sh .update/new/install.sh --dir "$PWD" --non-interactive --version "$1" \
    || die "The installer of $1 stopped. Nothing was changed; see: docker compose logs updater"
}

# would_restart SERVICE: whether `up` would replace its container. Compose compares the same.
would_restart() {
  _c=$(docker compose ps -aq "$1" | head -n 1)
  _old=$(docker inspect -f '{{index .Config.Labels "com.docker.compose.config-hash"}}' "$_c" 2>/dev/null)
  _new=$(docker compose config --hash "$1" | awk '{ print $2 }')
  [ -z "$_old" ] || [ "$_old" != "$_new" ]
}

job() { # version, and "keep" when ldk-server may not restart
  switched=
  { [ -f compose.yaml ] && [ -f .env ]; } || die "no Allod stack in $PWD"
  installed=$(sed -n 's/^ALLOD_VERSION=//p' .env | tail -n 1)
  # Equal: install.sh ran by hand, but its last steps (pull, up) did not.
  [ "$1" = "$installed" ] || newer "$1" "$installed" || die "$1 is not newer than the installed version ($installed)."
  umask 077
  rm -rf .update
  mkdir -p .update/old .update/new || die "cannot write to $PWD"
  trap restore EXIT
  trap 'exit 1' TERM INT
  for f in $FILES; do [ ! -f "$f" ] || cp -p "$f" ".update/old/$f"; done

  [ "$1" = "$installed" ] || fetch_files "$1"
  # One service at a time, so that Allod can show how far it is.
  services=$(docker compose config --services) || die "The stack of $1 is not valid. Nothing was changed."
  total=$(printf '%s\n' "$services" | grep -c .)
  pulled=0
  echo "@pull $pulled $total"
  for service in $services; do
    docker compose pull -q "$service" || die "The images of $1 could not be downloaded. Nothing was changed."
    pulled=$((pulled + 1))
    echo "@pull $pulled $total"
  done

  # The files are the new release's now, and `restore` puts the old ones back.
  if [ "${2:-}" = keep ] && would_restart ldk-server; then
    say "the Lightning node would restart, and payments are in flight: stopped"
    exit "$NEEDS_LIGHTNING"
  fi

  say '@state restarting'
  # From here on the new version may have changed the database: no way back.
  switched=1
  docker compose up -d \
    || die "$1 is installed, but not every service started. On the host: cd $PWD && docker compose up -d"
}

case ${1:-watch} in watch) watch; exit ;; job) shift; job "$@"; exit ;; *) say "unknown command"; exit 2 ;; esac
