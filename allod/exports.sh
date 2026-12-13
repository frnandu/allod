# Allod chain source on umbrelOS (SPEC §2.3.6).
#
# Allod declares no app dependency, so umbrelOS does not source the Bitcoin Node app's
# exports for it. Instead this file looks for that app itself:
#   umbrel-bitcoin  the Bitcoin Node app is installed: use its RPC (pruned or full). The
#                   bundled bitcoind idles as a standby; Allod offers to start it if
#                   that app stops answering (e.g. it was uninstalled).
#   umbrel-bitcoin-knots  the same with the Bitcoin Knots app (`bitcoin-knots`). When the
#                   saved one of these two is gone and the other is installed on the same
#                   network, Allod uses the other (the owner swapped Core for Knots).
#   bundled         otherwise: run Allod's own pruned bitcoind
# The first start saves the choice and the network to data/umbrel-chain.env
# (hooks/pre-start); later starts reuse it, so installing or removing the Bitcoin Node
# app never switches a running node to another chain source. The owner can still point
# ldk-server elsewhere in Allod's Settings > Bitcoin > Chain source.
#
# Sourced by umbrelOS's app script under `set -euo pipefail`: no exit, no writes.

allod_data_root="${EXPORTS_APP_DATA_DIR:-${EXPORTS_APP_DIR}/data}"
allod_chain_file="${allod_data_root}/umbrel-chain.env"
allod_btc_app_dir="${UMBREL_ROOT}/app-data/bitcoin"

# The bundled bitcoind's RPC users, whether it runs or idles as a standby.
# derive_entropy and app_entropy_identifier come from umbrelOS's app script.
# shellcheck disable=SC2154
APP_ALLOD_BUNDLED_RPC_PASS="$(derive_entropy "${app_entropy_identifier}-bitcoind-rpc")"
APP_ALLOD_BUNDLED_RO_RPC_PASS="$(derive_entropy "${app_entropy_identifier}-bitcoind-ro-rpc")"
export APP_ALLOD_BUNDLED_RPC_USER="ldk"
export APP_ALLOD_BUNDLED_RPC_PASS
export APP_ALLOD_BUNDLED_RO_RPC_USER="allod-ro"
export APP_ALLOD_BUNDLED_RO_RPC_PASS
allod_bundled_address="allod_bitcoind_1:8332"

allod_chain=""
allod_network=""
if [[ -f "${allod_chain_file}" ]]; then
	allod_chain="$(sed -n 's/^ALLOD_UMBREL_CHAIN=//p' "${allod_chain_file}" | head -n 1)" || true
	allod_network="$(sed -n 's/^ALLOD_UMBREL_NETWORK=//p' "${allod_chain_file}" | head -n 1)" || true
fi

# Leftover files of an uninstalled app don't count. Capture first: under pipefail,
# `grep -q` closing the pipe early would fail the whole test.
allod_installed_apps=""
allod_can_list_apps=0
if declare -F list_installed_apps > /dev/null; then
	allod_can_list_apps=1
	allod_installed_apps="$(list_installed_apps 2> /dev/null)" || true
fi

# True when Umbrel app $1 is installed and was started once (its .env holds the RPC
# credentials and exists from its first start).
allod_app_ready() {
	local dir="${UMBREL_ROOT}/app-data/$1"
	[[ -f "${dir}/umbrel-app.yml" ]] && [[ -f "${dir}/.env" ]] || return 1
	[[ "${allod_can_list_apps}" == 1 ]] || return 0
	grep -qx -- "$1" <<< "${allod_installed_apps}"
}

case "${allod_chain}" in
	umbrel-bitcoin | umbrel-bitcoin-knots | bundled) ;;
	*)
		allod_chain="bundled"
		if allod_app_ready bitcoin; then
			allod_chain="umbrel-bitcoin"
		elif allod_app_ready bitcoin-knots; then
			allod_chain="umbrel-bitcoin-knots"
		fi
		;;
esac

# The network an Umbrel Bitcoin app runs on: its settings.json `chain`, else mainnet
# (the same rule as both apps' exports.sh).
allod_app_network() {
	local chain
	chain="$(jq -r '.chain // empty' "${UMBREL_ROOT}/app-data/$1/data/app/settings.json" 2> /dev/null)" || true
	case "${chain}" in
		test) echo "testnet" ;;
		testnet4 | signet | regtest) echo "${chain}" ;;
		*) echo "bitcoin" ;;
	esac
}

# Bitcoin Core and Bitcoin Knots are interchangeable on Umbrel: the owner may replace
# one with the other. When the saved app is gone and the other is installed on the same
# network, follow it instead of pointing at a dead address with empty credentials.
allod_swap_app=""
allod_swap_chain=""
case "${allod_chain}" in
	umbrel-bitcoin) allod_swap_app="bitcoin-knots" allod_swap_chain="umbrel-bitcoin-knots" ;;
	umbrel-bitcoin-knots) allod_swap_app="bitcoin" allod_swap_chain="umbrel-bitcoin" ;;
esac
if [[ -n "${allod_swap_app}" ]] && ! allod_app_ready "${allod_chain#umbrel-}" && allod_app_ready "${allod_swap_app}"; then
	if [[ -z "${allod_network}" ]] || [[ "$(allod_app_network "${allod_swap_app}")" == "${allod_network}" ]]; then
		allod_chain="${allod_swap_chain}"
	fi
fi

if [[ "${allod_chain}" == umbrel-bitcoin* ]]; then
	# Each app's stable address on umbrel_main_network and RPC port (its exports.sh), and
	# the RPC credentials it keeps in its .env.
	if [[ "${allod_chain}" == "umbrel-bitcoin-knots" ]]; then
		allod_btc_app_dir="${UMBREL_ROOT}/app-data/bitcoin-knots"
		allod_btc_rpc_address="10.21.21.7:9332"
		allod_btc_user_var="APP_BITCOIN_KNOTS_RPC_USER"
		allod_btc_pass_var="APP_BITCOIN_KNOTS_RPC_PASS"
	else
		allod_btc_rpc_address="10.21.21.8:8332"
		allod_btc_user_var="APP_BITCOIN_RPC_USER"
		allod_btc_pass_var="APP_BITCOIN_RPC_PASS"
	fi
	# Read through ${!var} below.
	# shellcheck disable=SC2034
	APP_BITCOIN_RPC_USER=""
	# shellcheck disable=SC2034
	APP_BITCOIN_RPC_PASS=""
	# shellcheck disable=SC2034
	APP_BITCOIN_KNOTS_RPC_USER=""
	# shellcheck disable=SC2034
	APP_BITCOIN_KNOTS_RPC_PASS=""
	if [[ -f "${allod_btc_app_dir}/.env" ]]; then
		# shellcheck disable=SC1090,SC1091
		. "${allod_btc_app_dir}/.env" || true
	fi
	allod_btc_rpc_user="${!allod_btc_user_var:-}"
	allod_btc_rpc_pass="${!allod_btc_pass_var:-}"
	if [[ -z "${allod_network}" ]]; then
		allod_network="$(allod_app_network "${allod_chain#umbrel-}")"
	fi
	export APP_ALLOD_BITCOIND_RPC_ADDRESS="${allod_btc_rpc_address}"
	export APP_ALLOD_BITCOIND_RPC_USER="${allod_btc_rpc_user}"
	export APP_ALLOD_BITCOIND_RPC_PASS="${allod_btc_rpc_pass}"
	# The app has one RPC user; Allod's sync-progress reads use it too.
	export APP_ALLOD_BITCOIND_RO_RPC_USER="${allod_btc_rpc_user}"
	export APP_ALLOD_BITCOIND_RO_RPC_PASS="${allod_btc_rpc_pass}"
	export APP_ALLOD_LDK_CHAIN="external-bitcoind"
	export APP_ALLOD_STANDBY="1"
	export APP_ALLOD_STANDBY_RPC_ADDRESS="${allod_bundled_address}"
	export APP_ALLOD_STANDBY_RPC_USER="${APP_ALLOD_BUNDLED_RPC_USER}"
	export APP_ALLOD_STANDBY_RPC_PASS="${APP_ALLOD_BUNDLED_RPC_PASS}"
else
	allod_network="${allod_network:-bitcoin}"
	export APP_ALLOD_BITCOIND_RPC_ADDRESS="${allod_bundled_address}"
	export APP_ALLOD_BITCOIND_RPC_USER="${APP_ALLOD_BUNDLED_RPC_USER}"
	export APP_ALLOD_BITCOIND_RPC_PASS="${APP_ALLOD_BUNDLED_RPC_PASS}"
	export APP_ALLOD_BITCOIND_RO_RPC_USER="${APP_ALLOD_BUNDLED_RO_RPC_USER}"
	export APP_ALLOD_BITCOIND_RO_RPC_PASS="${APP_ALLOD_BUNDLED_RO_RPC_PASS}"
	export APP_ALLOD_LDK_CHAIN="bundled"
	export APP_ALLOD_STANDBY="0"
	export APP_ALLOD_STANDBY_RPC_ADDRESS=""
	export APP_ALLOD_STANDBY_RPC_USER=""
	export APP_ALLOD_STANDBY_RPC_PASS=""
fi

case "${allod_network}" in
	bitcoin | testnet | testnet4 | signet | regtest) ;;
	*) allod_network="bitcoin" ;;
esac

export APP_ALLOD_CHAIN_SOURCE="${allod_chain}"
export APP_ALLOD_NETWORK="${allod_network}"

# Mainnet LSPS2 LSPs for just-in-time receive channels (comma-separated, same as
# deploy/.env.example: Megalith and Stable Channels); none on test networks.
if [[ "${allod_network}" == "bitcoin" ]]; then
	export APP_ALLOD_LSPS2_LSP="034066e29e402d9cf55af1ae1026cc5adf92eed1e0e421785442f53717ad1453b0@64.23.159.177:9735,0388948c5c7775a5eda3ee4a96434a270f20f5beeed7e9c99f242f21b87d658850@stablechannels.com:9735"
else
	export APP_ALLOD_LSPS2_LSP=""
fi
