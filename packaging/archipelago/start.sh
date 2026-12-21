#!/usr/bin/env bash
# The container's main program. Always the image's own, on its read-only root: it has the
# image's `allod` choose what runs (an update installed in the web UI, checked again at
# every start, or the image's own services: run.sh) and starts over when Allod asks for it.
set -uo pipefail

child='' stopping=''
# shellcheck disable=SC2317,SC2329 # called by the trap below
stop() {
  stopping=1
  [ -z "$child" ] || kill -TERM "$child" 2>/dev/null || true
}
trap stop TERM INT

while [ -z "$stopping" ]; do
  /usr/local/bin/allod self-update exec &
  child=$!
  status=0
  wait "$child" || status=$?
  # A signal ends `wait` before the services are down.
  while kill -0 "$child" 2>/dev/null; do
    status=0
    wait "$child" || status=$?
  done
  [ "$status" = 75 ] || exit "$status"
done
