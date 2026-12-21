#!/usr/bin/env bash
# ldk-chain-problem.sh: what Allod's Settings show when the Bitcoin source does not work.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
server=''
trap '[ -z "$server" ] || kill "$server" 2>/dev/null || true; rm -rf "$tmp"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
# shellcheck source=images/ldk-server/ldk-chain-problem.sh
source "$here/ldk-chain-problem.sh"

export CHAIN_PROBLEM=$tmp/problem.json chain_request_id=req-1
chain_problem 'a "quoted" reason'
[ "$(jq -r '.request_id + "|" + .message' "$CHAIN_PROBLEM")" = 'req-1|a "quoted" reason' ] || fail "report"
chain_problem_solved
[ ! -e "$CHAIN_PROBLEM" ] || fail "solved"

cat >"$tmp/server.py" <<'PY'
import http.server, sys
class Node(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        auth = self.headers.get("Authorization", "")
        ok = auth in ("Bearer abcd", "Basic dTpw")  # u:p
        self.send_response(404 if self.path != "/" else 200 if ok else 401)
        self.send_header("Content-Length", "0"); self.end_headers()
    def log_message(self, *a): pass
s = http.server.HTTPServer(("127.0.0.1", 0), Node)
print(s.server_port, flush=True)
s.serve_forever()
PY
python3 -I "$tmp/server.py" >"$tmp/port" & server=$!
for _ in $(seq 100); do [ -s "$tmp/port" ] && break; sleep 0.05; done
node=127.0.0.1:$(cat "$tmp/port")

export BITCOIND_CURL_CONFIG=$tmp/curl LDK_BITCOIND_RPC_PASS=abcd
echo 'user = "u:p"' >"$BITCOIND_CURL_CONFIG"
[ -z "$(bitcoind_problem "$node")" ] || fail "a good password is no problem"
[ -z "$(CHAIN_PROXY_RPC_BEARER=1 bitcoind_problem "$node")" ] || fail "a good token is no problem"
echo 'user = "u:wrong"' >"$BITCOIND_CURL_CONFIG"
[[ $(bitcoind_problem "$node") == *"refused the RPC user and password."* ]] || fail "wrong password"
[[ $(LDK_BITCOIND_RPC_PASS=ff CHAIN_PROXY_RPC_BEARER=1 bitcoind_problem "$node") == *"refused the RPC token."* ]] || fail "wrong token"
[[ $(bitcoind_problem "$node/other") == *"HTTP 404"* ]] || fail "not a node"
[[ $(bitcoind_problem 127.0.0.1:1) == *"cannot connect to the Bitcoin node at 127.0.0.1:1."* ]] || fail "no node"
echo "PASS: Bitcoin source problems are reported"
