#!/usr/bin/env bash
# Publishes an Allod server release on Nostr, once it is out on GitHub (git tag) and Docker Hub
# (images). Everything is signed by the Allod release key through ngit:
#   1. renders the Compose bundle from the git ref, pinned to the Docker Hub digests
#   2. pushes the git tag to the nostr remote (main releases)
#   3. publishes the release (kind 30063) with the bundle, install.sh and SHA256SUMS on
#      Allod's Blossom servers; install.sh finds it with `allod release fetch`
#   4. copies the images from Docker Hub with their digests and publishes them as Nostr
#      container repositories (blobs on Blossom, served by ncontainer.io/allod.me)
# Refs with packaging/archipelago also get the allod-archipelago image and, in the release,
# allod-archipelago-manifest.yml: Archipelago's app manifest, which pulls the same digest from
# the registry: Archipelago's fixed list of registries does not have ncontainer.io.
# The wallet app (Android and desktop, NIP-82 app me.allod) has its own versions and releases:
# scripts/publish-app.sh.
#
# Usage: scripts/publish-nostr.sh <version> [options]
#   scripts/publish-nostr.sh 0.3.1
#   scripts/publish-nostr.sh nightly-20261117-1200 --nightly --ref 92adeee
# Options:
#   --nightly        nightly channel: no git tag push
#   --ref REF        git ref to render from (default v<version>; with --nightly, HEAD)
#   --registry REG   where the images are (default docker.io/allodme)
#   --notes TEXT     release notes instead of the "## <version>" section of CHANGELOG.md
#                    (scripts/release-notes.sh: at the tag, else the working tree's, else
#                    the commit titles since the previous release)
#   --replace        the release exists already: replace its notes (it keeps its files);
#                    with --skip-images, nothing else is published
#   --skip-images    do not publish the container images (step 4) and the Archipelago manifest
#   --yes            do not ask before publishing
#
# Needs: git, docker, jq, curl, ngit with the Allod account (ngit account login), and
# a git remote with a nostr:// URL for the Allod repository (origin, in a clone made with ngit).
set -euo pipefail

SIGNER=${ALLOD_NOSTR_SIGNER:-allod}
RELAYS=(wss://relay.ditto.pub wss://relay.primal.net)
IMAGES=(allod allod-bitcoind allod-gossip allod-ldk-server allod-tunnel allod-tor)
NCONTAINER=ncontainer.io/allod.me
SKOPEO=quay.io/skopeo/stable:v1.18.0

replace=() version='' channel=main ref='' registry=docker.io/allodme notes='' images=1 yes=0
die() { echo "error: $*" >&2; exit 1; }
step() { printf '\n== %s\n' "$*" >&2; }

while [ $# -gt 0 ]; do
  case $1 in
    --nightly) channel=nightly; shift ;;
    --ref) ref=${2:?--ref needs a value}; shift 2 ;;
    --registry) registry=${2:?--registry needs a value}; shift 2 ;;
    --replace) replace=(--edit); shift ;;
    --notes) notes=${2:?--notes needs a value}; shift 2 ;;
    --skip-images) images=0; shift ;;
    # Server releases no longer carry the app; kept so older commands still work.
    --skip-android) shift ;;
    --android-only|--android-notes|--skip-desktop) die "$1: the app has its own script now, scripts/publish-app.sh" ;;
    --yes) yes=1; shift ;;
    -h|--help) sed -n '2,/^set -euo/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0 ;;
    -*) die "unknown option $1 (see --help)" ;;
    *) [ -z "$version" ] || die "one version only"; version=${1#v}; shift ;;
  esac
done
[ -n "$version" ] || die "usage: $0 <version> [options] (see --help)"
case $channel in
  main) ref=${ref:-v$version} ;; # notes: CHANGELOG.md, below
  nightly) ref=${ref:-HEAD}
        notes=${notes:-"Nightly build $version: untested, for signet/testnet4, not for real funds. Images on $registry, pinned by digest."} ;;
esac

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
tools=(git ngit docker jq curl)
for t in "${tools[@]}"; do command -v "$t" >/dev/null || die "missing $t"; done
# The remote with a nostr:// push URL, whatever its name (origin in an ngit clone).
nostr_remote=$(git remote -v | awk '$2 ~ /^nostr:\/\// && $3 == "(push)" { print $1; exit }')
[ -n "$nostr_remote" ] || die "no git remote with a nostr:// URL"
commit=$(git rev-parse --verify -q "$ref^{commit}") || die "unknown git ref $ref"
if [ "$channel" = main ] && [ -z "$notes" ]; then
  # The "## <version>" section of CHANGELOG.md (scripts/release-notes.sh), then what the
  # release holds.
  changes=$(scripts/release-notes.sh "$version" --ref "$commit") || die "no release notes for $version"
  notes="$changes

Compose bundle for VPS installs. Images on ncontainer.io/allod.me and $registry, pinned by digest."
fi
# The git tag the release names.
release_tag=''
if [ "$channel" = main ]; then
  release_tag=v$version
  git show-ref --verify -q "refs/tags/$release_tag" || die "no git tag $release_tag (create it on the commit to release)"
fi

work=$(mktemp -d)
trap 'git worktree remove --force "$work/src" >/dev/null 2>&1 || true; rm -rf "$work"' EXIT

hub_digest() {
  local d
  d=$(curl -fsSL "https://hub.docker.com/v2/repositories/${registry#docker.io/}/$1/tags/$version" | jq -r '.digest // empty') \
    || die "cannot read $registry/$1:$version from Docker Hub"
  [ -n "$d" ] || die "$registry/$1:$version has no digest"
  echo "$d"
}

git worktree add -q --detach "$work/src" "$commit"
mkdir -p "$work/dist"

step "Image digests for $version on $registry"
for i in "${IMAGES[@]}"; do
  d=$(hub_digest "$i")
  echo "$i=$registry/$i@$d"
done >"$work/digests.env"
sed 's/@sha256:\(.\{12\}\).*/@sha256:\1…/' "$work/digests.env" >&2

step "Rendering the bundle from $ref (${commit:0:12})"
(cd "$work/src" && bash scripts/render-bundle.sh "$version" "$work/digests.env" >&2)
mv "$work/src/dist"/* "$work/dist/"
(cd "$work/dist" && sha256sum -c SHA256SUMS >&2)
grep -q '^RELEASE_HELPER=.*@sha256:[0-9a-f]\{64\}}$' "$work/dist/install.sh" \
  || die "the rendered install.sh pins no release image"

# The Archipelago image is not part of the Compose bundle, so it stays out of digests.env.
archipelago_args=()
if [ "$images" = 1 ] && [ -f "$work/src/packaging/archipelago/manifest.yml" ]; then
  archipelago_digest=$(hub_digest allod-archipelago)
  step "Rendering the Archipelago manifest"
  bash "$work/src/scripts/render-archipelago.sh" "$version" "$registry/allod-archipelago@$archipelago_digest" "$work/archipelago"
  mv "$work/archipelago/manifest.yml" "$work/dist/allod-archipelago-manifest.yml"
  archipelago_args=(--platform-agnostic-file "$work/dist/allod-archipelago-manifest.yml")
  IMAGES+=(allod-archipelago)
fi

cat >&2 <<EOF

About to publish on Nostr, signed by the "$SIGNER" account (public, hard to retract):
  release   allod@$version  channel $channel  commit ${commit:0:12}
  files     $(cd "$work/dist" && echo *)
  images    $([ "$images" = 1 ] && echo "${IMAGES[*]} ($version)" || echo "skipped")
  git tag   $([ -n "$release_tag" ] && echo "push $release_tag to nostr" || echo "none")
EOF
echo "  notes:" >&2
while IFS= read -r line; do echo "    $line"; done <<<"$notes" >&2
if [ "$yes" != 1 ]; then
  read -r -p "Publish? [y/N] " a </dev/tty
  case $a in y|Y|yes) ;; *) die "nothing published" ;; esac
fi

relay_args=()
for r in "${RELAYS[@]}"; do relay_args+=(--relay "$r"); done

if [ -n "$release_tag" ]; then
  step "Pushing tag $release_tag to the nostr remote ($nostr_remote)"
  git push "$nostr_remote" "refs/tags/$release_tag:refs/tags/$release_tag" </dev/null
fi

step "Publishing release allod@$version"
tag_args=(); [ "$channel" = main ] && tag_args=(--tag "v$version")
file_args=(
  --platform-agnostic-file "$work/dist/allod-stack-$version.tar.gz"
  --platform-agnostic-file "$work/dist/install.sh"
  --platform-agnostic-file "$work/dist/SHA256SUMS"
  "${archipelago_args[@]}"
)
# Replacing: the release keeps the files it has (ngit refuses them a second time); the
# notes change.
[ ${#replace[@]} = 0 ] || file_args=()
ngit --signer "$SIGNER" release publish "$version" --app allod --channel "$channel" "${tag_args[@]}" \
  "${replace[@]}" --notes="$notes" "${file_args[@]}" "${relay_args[@]}" </dev/null

if [ "$images" = 1 ]; then
  # Container root is the calling user under rootless Docker.
  uid="$(id -u):$(id -g)"
  case $(docker info -f '{{range .SecurityOptions}}{{.}} {{end}}' 2>/dev/null) in *rootless*) uid=0:0 ;; esac
  mkdir -p "$work/oci"
  for i in "${IMAGES[@]}"; do
    step "Image $i:$version"
    # The published manifest names this digest, so copy exactly that.
    src="$registry/$i:$version"
    [ "$i" = allod-archipelago ] && src="$registry/$i@$archipelago_digest"
    docker run --rm --user "$uid" -v "$work/oci:/out" "$SKOPEO" \
      copy -q --all --preserve-digests "docker://$src" "oci:/out/$i:$version"
    ngit --signer "$SIGNER" container publish "$i" --layout "$work/oci/$i" \
      --source https://allod.me "${relay_args[@]}" </dev/null
  done
fi

step "Done: allod@$version on channel $channel"
echo "  release:  https://gitworkshop.dev/allod.me/relay.ngit.dev/allod/releases" >&2
[ "$images" = 1 ] && echo "  images:   $NCONTAINER/<image>:$version" >&2
exit 0
