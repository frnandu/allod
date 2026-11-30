#!/usr/bin/env bash
# Loads a locally built image on an Archipelago node and stages the manifest for
# Apps > Sideload app. Restarts the archipelago service, not the app.
# Usage: packaging/archipelago/sideload.sh user@node [image]
set -euo pipefail
node=${1:?usage: sideload.sh user@node [image]}
image=${2:-localhost/archy-allod:dev}
here=$(cd "$(dirname "$0")" && pwd)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
# Archipelago refuses unsigned registry images, so the staged manifest "builds" one layerless
# image from the loaded one. Keep app id `allod`.
sed -E 's#^    image: .*#    build:\n      context: /opt/archipelago/docker/allod\n      dockerfile: Dockerfile\n      tag: localhost/archy-allod:dev#; /^    pull_policy:/d; /^    # A release replaces/d' \
  "$here/manifest.yml" >"$stage/manifest.yml"
echo 'FROM localhost/archy-allod-prebuilt:dev' >"$stage/Dockerfile"
cp "$here/icon.svg" "$stage/allod.svg"
docker save "$image" | gzip >"$stage/image.tar.gz"
echo "$image" >"$stage/image"
ssh "$node" 'rm -rf ~/allod-sideload && mkdir -p ~/allod-sideload'
scp -q "$stage"/* "$node:allod-sideload/"
ssh -t "$node" 'set -eu; cd ~/allod-sideload
  gunzip -c image.tar.gz | podman load
  podman tag "$(cat image)" localhost/archy-allod-prebuilt:dev
  sudo mkdir -p /opt/archipelago/apps/allod /opt/archipelago/docker/allod
  sudo cp manifest.yml /opt/archipelago/apps/allod/
  sudo cp Dockerfile /opt/archipelago/docker/allod/
  sudo install -D -m 0644 allod.svg /opt/archipelago/web-ui/assets/img/app-icons/allod.svg
  sudo systemctl restart archipelago
  rm -f image.tar.gz'
echo "Staged. Dashboard: Apps > Sideload app, id allod, image localhost/archy-allod:dev, port 8199:8029"
