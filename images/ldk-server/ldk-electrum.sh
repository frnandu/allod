#!/usr/bin/env bash
# Stacks set up for Electrum, for ldk-entrypoint.sh.
# shellcheck shell=bash

# ldk-node no longer has an Electrum client (ldk-node #1278: servers before Electrum
# protocol 1.7 let a peer stall the wallet sync). An electrum stack moves to Esplora:
# the same provider's Esplora server for a known public one, else the stack's
# LDK_ESPLORA_URL. Prints the Esplora URL, or nothing when there is none to move to.
electrum_to_esplora() {
  local server=${1#*://}
  case "$server" in
    electrum.getalbypro.com:50002) echo "https://electrs.getalbypro.com" ;;
    electrum.blockstream.info:50002) echo "https://blockstream.info/api" ;;
    electrum.blockstream.info:60002) echo "https://blockstream.info/testnet/api" ;;
    *) [ -z "${LDK_ESPLORA_URL:-}" ] || echo "$LDK_ESPLORA_URL" ;;
  esac
}
