#!/usr/bin/env bash
# Why the node cannot start with the chosen Bitcoin source, for Allod's Settings: sourced by
# ldk-entrypoint.sh. Needs jq, curl, CHAIN_PROBLEM (the file) and chain_request_id.
# shellcheck shell=bash

# chain_problem MESSAGE: reported until chain_problem_solved, or another source is chosen
# (the file names the request it is about).
chain_problem() {
  # shellcheck disable=SC2154 # set by ldk-entrypoint.sh
  { jq -n --arg id "$chain_request_id" --arg message "$1" '{request_id: $id, message: $message}' \
      >"$CHAIN_PROBLEM.tmp" && chmod 0444 "$CHAIN_PROBLEM.tmp" &&
    mv -f "$CHAIN_PROBLEM.tmp" "$CHAIN_PROBLEM"; } 2>/dev/null || true
}
chain_problem_solved() { rm -f "$CHAIN_PROBLEM" 2>/dev/null || true; }

# bitcoind_problem ADDRESS: asks bitcoind itself and prints what is wrong. Prints nothing
# when it answers, or is connected but slow (a busy node can take minutes). The secret goes
# to curl through a file descriptor, never on its command line.
bitcoind_problem() {
  local address=$1 out code connected signin="user and password"
  out=$(
    curl -sS -o /dev/null -w '%{http_code} %{time_connect}' --connect-timeout 5 --max-time 10 \
      --config <(
        if [ "${CHAIN_PROXY_RPC_BEARER:-}" = 1 ]; then
          printf 'header = "Authorization: Bearer %s"\n' "$LDK_BITCOIND_RPC_PASS"
        else
          cat "$BITCOIND_CURL_CONFIG"
        fi
      ) -H 'content-type: application/json' \
      --data '{"jsonrpc":"1.0","id":"ldk-entrypoint","method":"getblockchaininfo","params":[]}' \
      "http://$address/" 2>/dev/null
  ) || true
  read -r code connected <<<"$out"
  [ "${CHAIN_PROXY_RPC_BEARER:-}" = 1 ] && signin=token
  case "$code" in
    2??|500|503) ;;
    401|403) echo "The Bitcoin node at $address refused the RPC $signin." ;;
    ''|000)
      [[ "$connected" =~ [1-9] ]] || echo "The Lightning node cannot connect to the Bitcoin node at $address." ;;
    *) echo "$address does not answer like a Bitcoin node (HTTP $code)." ;;
  esac
}
