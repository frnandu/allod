#!/usr/bin/env bash
# electrum_to_esplora: an Electrum stack moves to the same provider's Esplora server, else
# the stack's own Esplora URL, else nowhere.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
fail() { echo "FAIL: $*" >&2; exit 1; }
# shellcheck source=images/ldk-server/ldk-electrum.sh
source "$here/ldk-electrum.sh"

unset LDK_ESPLORA_URL
[ "$(electrum_to_esplora ssl://electrum.getalbypro.com:50002)" = https://electrs.getalbypro.com ] || fail alby
[ "$(electrum_to_esplora ssl://electrum.blockstream.info:50002)" = https://blockstream.info/api ] || fail blockstream
[ "$(electrum_to_esplora ssl://electrum.blockstream.info:60002)" = https://blockstream.info/testnet/api ] || fail "blockstream testnet"
[ -z "$(electrum_to_esplora ssl://my.electrum.example:50002)" ] || fail "unknown server"
[ -z "$(electrum_to_esplora "")" ] || fail "no server"
# The stack's Esplora server (the regtest stack's electrs serves both).
[ "$(LDK_ESPLORA_URL=http://electrs:3002 electrum_to_esplora tcp://electrs:50001)" = http://electrs:3002 ] || fail "stack esplora"
# A known provider wins over the stack's.
[ "$(LDK_ESPLORA_URL=http://x:3002 electrum_to_esplora ssl://electrum.getalbypro.com:50002)" = https://electrs.getalbypro.com ] || fail "provider first"
echo "PASS: Electrum stacks move to Esplora"
