#!/usr/bin/env bash
# What ldk-server announces about itself, for ldk-entrypoint.sh.
# shellcheck shell=bash

# Sets ALIAS (trimmed LDK_ALIAS) and, without one, empties ANNOUNCE: ldk-node refuses to
# start ("Given node alias is invalid") with announcement addresses but no alias. The node
# still listens, so peers reach it through its connection string (pubkey@address).
resolve_announce() {
  ALIAS=${LDK_ALIAS:-}
  ALIAS=${ALIAS#"${ALIAS%%[![:space:]]*}"}
  ALIAS=${ALIAS%"${ALIAS##*[![:space:]]}"}
  if [ -z "$ALIAS" ] && [ -n "$ANNOUNCE" ]; then
    log "not announcing $ANNOUNCE: announcing needs a node alias (set ALLOD_ALIAS); peers can still connect there"
    ANNOUNCE=""
  fi
}
