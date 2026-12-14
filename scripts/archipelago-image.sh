#!/usr/bin/env bash
# Builds the Archipelago image from this checkout, for tests and sideloading (amd64 or the
# host's architecture; nothing is pushed). ldk-server comes from the published image of the
# same pin, since building it takes very long.
# Usage: scripts/archipelago-image.sh [tag]   (default localhost/archy-allod:dev)
set -euo pipefail
cd "$(dirname "$0")/.."
tag=${1:-localhost/archy-allod:dev}
profile=${CARGO_PROFILE:-release}
rev=$(sed -n 's/^ARG LDK_SERVER_REV=//p' images/ldk-server.Dockerfile)
version=dev-$(git rev-parse --short HEAD)
for target in allod gossip; do
  docker build -f images/allod.Dockerfile --target "$target" --build-arg "CARGO_PROFILE=$profile" \
    -t "localhost/allod-src-$target:dev" .
done
docker build -f images/bitcoind.Dockerfile -t localhost/allod-src-bitcoind:dev .
docker build -f images/tor.Dockerfile -t localhost/allod-src-tor:dev .
docker build -f images/ldk-server.Dockerfile --build-arg "LDK_BINARIES=docker.io/allodme/allod-ldk-server:ldk-$rev" \
  -t localhost/allod-src-ldk:dev .
docker build \
  --build-arg ALLOD_IMAGE=localhost/allod-src-allod:dev \
  --build-arg LDK_IMAGE=localhost/allod-src-ldk:dev \
  --build-arg GOSSIP_IMAGE=localhost/allod-src-gossip:dev \
  --build-arg BITCOIN_IMAGE=localhost/allod-src-bitcoind:dev \
  --build-arg TOR_IMAGE=localhost/allod-src-tor:dev \
  --build-arg "ALLOD_BUILD_VERSION=$version" \
  -t "$tag" packaging/archipelago
echo "built $tag"
