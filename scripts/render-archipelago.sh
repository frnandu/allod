#!/usr/bin/env bash
# Archipelago app files for one published image: the manifest with its version and image
# filled in, and the icon.
# Usage: scripts/render-archipelago.sh <version> <image@sha256:digest> <outdir>
set -euo pipefail
version=${1:?usage: render-archipelago.sh <version> <image> <outdir>}
image=${2:?image missing}
out=${3:?output directory missing}
src=$(cd "$(dirname "$0")/.." && pwd)/packaging/archipelago
[[ $image =~ @sha256:[0-9a-f]{64}$ ]] || { echo "image must be pinned by digest: $image" >&2; exit 1; }
mkdir -p "$out"
sed -E -e "s#^  version: .*#  version: $version#" -e "s#^    image: .*#    image: $image#" \
  -e '/^    # A release replaces version and image/d' "$src/manifest.yml" >"$out/manifest.yml"
for line in "  version: $version" "    image: $image"; do
  grep -qxF -- "$line" "$out/manifest.yml" || { echo "manifest.yml no longer has the lines to replace" >&2; exit 1; }
done
cp "$src/icon.svg" "$out/allod.svg"
