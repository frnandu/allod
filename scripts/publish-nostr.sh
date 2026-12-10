#!/usr/bin/env bash
# Publishes an Allod release on Nostr, once it is out on GitHub (git tag) and Docker Hub
# (images). Everything is signed by the Allod release key through ngit:
#   1. renders the Compose bundle from the git ref, pinned to the Docker Hub digests
#   2. pushes the git tag to the nostr remote (main releases)
#   3. publishes the release (kind 30063) with the bundle, install.sh and SHA256SUMS on
#      Allod's Blossom servers; install.sh finds it with `allod release fetch`
#   4. copies the images from Docker Hub with their digests and publishes them as Nostr
#      container repositories (blobs on Blossom, served by ncontainer.io/allod.me)
#   5. (main releases) builds the Android app from the same ref, signs it with the release key,
#      checks it (scripts/android-release-check.sh) and publishes it as its own NIP-82 app,
#      me.allod@<version>, also on the Zapstore relay: Zapstore lists it and the app updates
#      itself from it. Release notes: the "## <version>" section of android/CHANGELOG.md.
# Refs with packaging/archipelago also get the allod-archipelago image and, in the release,
# allod-archipelago-manifest.yml: Archipelago's app manifest, which pulls the same digest from
# the registry: Archipelago's fixed list of registries does not have ncontainer.io.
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
#                    with --skip-images --skip-android, nothing else is published
#   --skip-images    do not publish the container images (step 4) and the Archipelago manifest
#   --skip-android   server only: steps 1-4, no Android app (nightlies always skip it)
#   --android-only   Android only: step 5 from git tag android-v<version> (or --ref TAG),
#                    for an app version with no server release of its own (the two are
#                    separate NIP-82 apps, so their versions need not move together)
#   --android-notes TEXT  Android release notes instead of android/CHANGELOG.md
#   --yes            do not ask before publishing
#
# Needs: git, docker, jq, curl, ngit with the Allod account (ngit account login), and
# a git remote with a nostr:// URL for the Allod repository (origin, in a clone made with ngit).
# The Android step also needs JDK 17, an Android SDK with build-tools (ANDROID_HOME or
# android/local.properties), unzip, and the release signing key:
#   ALLOD_ANDROID_KEYSTORE           path to the keystore (keep it out of the repository)
#   ALLOD_ANDROID_KEYSTORE_PASSWORD  its password
#   ALLOD_ANDROID_KEY_ALIAS          key alias (default allod)
#   ALLOD_ANDROID_KEY_PASSWORD       key password (default: the keystore password)
# android/release-cert.sha256 at the released ref pins that key's certificate; every
# release must be signed with it, or installed apps refuse the update. Once, before the
# first Android release the script also creates the NIP-82 app me.allod (name, icon, and
# android/app-description.md), after the same confirmation.
set -euo pipefail

SIGNER=${ALLOD_NOSTR_SIGNER:-allod}
RELAYS=(wss://relay.ditto.pub wss://relay.primal.net)
IMAGES=(allod allod-bitcoind allod-gossip allod-ldk-server allod-tunnel allod-tor)
NCONTAINER=ncontainer.io/allod.me
SKOPEO=quay.io/skopeo/stable:v1.18.0

replace=() version='' channel=main ref='' registry=docker.io/allodme notes='' images=1 yes=0 android=1 android_notes='' server=1
ANDROID_APP=me.allod
ANDROID_ICON=https://allod.me/icon-512.png
# Where Zapstore reads the app's source; same as repository in android/zapstore.yaml.
ANDROID_REPOSITORY=https://gitworkshop.dev/npub1md8jahxf2u9fh2mlufaa3kjhshn96wm8eqyck7y99fmyd76jwynq99sxe7/relay.ngit.dev/allod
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
    --skip-android) android=0; shift ;;
    --android-only) server=0; images=0; shift ;;
    --android-notes) android_notes=${2:?--android-notes needs a value}; shift 2 ;;
    --yes) yes=1; shift ;;
    -h|--help) sed -n '2,/^set -euo/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0 ;;
    -*) die "unknown option $1 (see --help)" ;;
    *) [ -z "$version" ] || die "one version only"; version=${1#v}; shift ;;
  esac
done
[ -n "$version" ] || die "usage: $0 <version> [options] (see --help)"
if [ "$server" = 0 ]; then
  [ "$android" = 1 ] || die "--android-only and --skip-android leave nothing to publish"
  [ "$channel" = main ] || die "--android-only publishes main releases only"
  ref=${ref:-android-v$version}
fi
case $channel in
  main) ref=${ref:-v$version} ;; # notes: CHANGELOG.md, below
  nightly) ref=${ref:-HEAD}; android=0
        notes=${notes:-"Nightly build $version: untested, for signet/testnet4, not for real funds. Images on $registry, pinned by digest."} ;;
esac

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
tools=(git ngit); [ "$server" = 1 ] && tools+=(docker jq curl)
for t in "${tools[@]}"; do command -v "$t" >/dev/null || die "missing $t"; done
# The remote with a nostr:// push URL, whatever its name (origin in an ngit clone).
nostr_remote=$(git remote -v | awk '$2 ~ /^nostr:\/\// && $3 == "(push)" { print $1; exit }')
[ -n "$nostr_remote" ] || die "no git remote with a nostr:// URL"
commit=$(git rev-parse --verify -q "$ref^{commit}") || die "unknown git ref $ref"
if [ "$channel" = main ] && [ "$server" = 1 ] && [ -z "$notes" ]; then
  # The "## <version>" section of CHANGELOG.md (scripts/release-notes.sh), then what the
  # release holds.
  changes=$(scripts/release-notes.sh "$version" --ref "$commit") || die "no release notes for $version"
  notes="$changes

Compose bundle for VPS installs. Images on ncontainer.io/allod.me and $registry, pinned by digest."
fi
# The git tag the release names: v<version>, or for --android-only the tag given as ref.
release_tag=''
if [ "$channel" = main ]; then
  release_tag=v$version
  [ "$server" = 0 ] && release_tag=$ref
  git show-ref --verify -q "refs/tags/$release_tag" || die "no git tag $release_tag (create it on the commit to release)"
fi
if [ "$android" = 1 ]; then
  # Fail before anything is built or published.
  command -v unzip >/dev/null || die "missing unzip (Android step; --skip-android to leave it out)"
  scripts/android-release-check.sh code "$version" >/dev/null
  # The app's version lives in android/version.properties. Zapstore checks the APK against the
  # source at the release tag, so the tag must carry this exact version and package.
  app_version=$(git show "$commit:android/version.properties" 2>/dev/null | sed -n 's/^version=//p' | tr -d '[:space:]')
  [ "$app_version" = "$version" ] \
    || die "android/version.properties at $ref is ${app_version:-missing}, not $version: run \`just android-version $version\`, commit, and tag that commit (or --skip-android)"
  git show "$commit:android/app/build.gradle.kts" | grep -q "namespace = \"$ANDROID_APP\"" \
    || die "android/app/build.gradle.kts at $ref does not declare namespace \"$ANDROID_APP\": Zapstore would flag the APK as differing from its source"
  # Zapstore finds the source of an APK by its version: a tag v<version> wins over
  # android-v<version>. For an app-only release, that tag must not name other code.
  if [ "$server" = 0 ] && v_commit=$(git rev-parse -q --verify "refs/tags/v$version^{commit}"); then
    [ "$v_commit" = "$commit" ] \
      || die "tag v$version (server release) is on another commit than $ref; Zapstore would check the app against it: release the app as another version"
  fi
  if [ -z "${ALLOD_ANDROID_KEYSTORE:-}" ] || [ ! -f "$ALLOD_ANDROID_KEYSTORE" ]; then
    die "ALLOD_ANDROID_KEYSTORE must name the Android release keystore (or --skip-android)"
  fi
  [ -n "${ALLOD_ANDROID_KEYSTORE_PASSWORD:-}" ] || die "ALLOD_ANDROID_KEYSTORE_PASSWORD is not set"
  git cat-file -e "$commit:android/release-cert.sha256" 2>/dev/null \
    || die "android/release-cert.sha256 is missing at $ref: commit the release certificate's SHA-256 first"
  if [ -z "$android_notes" ]; then
    android_notes=$(git show "$commit:android/CHANGELOG.md" 2>/dev/null \
      | awk -v v="## $version" '$0 == v {on=1; next} on && /^## / {exit} on {print}' \
      | sed -e '/./,$!d' | tac | sed -e '/./,$!d' | tac)
    [ -n "$android_notes" ] || die "no \"## $version\" section in android/CHANGELOG.md at $ref (or pass --android-notes)"
  fi
  android_app_new=0
  ngit release app view "$ANDROID_APP" >/dev/null 2>&1 </dev/null || android_app_new=1
  if [ "$android_app_new" = 1 ]; then
    git cat-file -e "$commit:android/app-description.md" 2>/dev/null \
      || die "android/app-description.md is missing at $ref (needed to create the NIP-82 app)"
  fi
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

if [ "$server" = 1 ]; then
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
fi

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

android_platform_args=()
if [ "$android" = 1 ]; then
  step "Building the Android app $ANDROID_APP $version from $ref"
  [ -f android/local.properties ] && cp android/local.properties "$work/src/android/local.properties"
  (cd "$work/src/android" && ./gradlew --no-daemon -q clean assembleRelease >&2)
  apk="$work/dist/allod-android-$version.apk"
  cp "$work/src/android/app/build/outputs/apk/release/app-release.apk" "$apk"
  step "Checking the APK"
  platforms=$(bash "$work/src/scripts/android-release-check.sh" apk "$apk" "$version")
  for p in $platforms; do android_platform_args+=(--platform "$p"); done
fi

cat >&2 <<EOF

About to publish on Nostr, signed by the "$SIGNER" account (public, hard to retract):
  release   $([ "$server" = 1 ] && echo "allod@$version  channel $channel" || echo "allod: skipped (--android-only)")  commit ${commit:0:12}
  files     $(cd "$work/dist" && echo *)
  images    $([ "$images" = 1 ] && echo "${IMAGES[*]} ($version)" || echo "skipped")
  git tag   $([ -n "$release_tag" ] && echo "push $release_tag to nostr" || echo "none")
  android   $([ "$android" = 1 ] && echo "$ANDROID_APP@$version (${android_platform_args[*]//--platform /}), also on relay.zapstore.dev" || echo "skipped")
  app       $([ "$android" = 1 ] && [ "${android_app_new:-0}" = 1 ] && echo "create NIP-82 app $ANDROID_APP (first Android release)" || echo "-")
EOF
if [ "$server" = 1 ]; then
  echo "  notes:" >&2
  while IFS= read -r line; do echo "    $line"; done <<<"$notes" >&2
fi
if [ "$android" = 1 ]; then
  echo "  android notes:" >&2
  while IFS= read -r line; do echo "    $line"; done <<<"$android_notes" >&2
fi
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

if [ "$server" = 1 ]; then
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
fi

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

if [ "$android" = 1 ]; then
  if [ "$android_app_new" = 1 ]; then
    step "Creating the NIP-82 app $ANDROID_APP"
    ngit --signer "$SIGNER" release app init --id "$ANDROID_APP" --name Allod \
      --summary "Lightning wallet for your Allod node, over Nostr Wallet Connect" \
      --description-file "$work/src/android/app-description.md" \
      --icon "$ANDROID_ICON" --website https://allod.me --license MIT \
      --repository "$ANDROID_REPOSITORY" \
      "${android_platform_args[@]}" --zapstore-relay "${relay_args[@]}" </dev/null
  fi
  step "Publishing release $ANDROID_APP@$version (Android)"
  ngit --signer "$SIGNER" release publish "$version" --app "$ANDROID_APP" --channel main --tag "$release_tag" \
    --notes="$android_notes" \
    --file "$apk" "${android_platform_args[@]}" \
    --add-application-platforms --zapstore-relay \
    "${relay_args[@]}" </dev/null
fi

step "Done: $([ "$server" = 1 ] && echo "allod@$version" || echo "$ANDROID_APP@$version") on channel $channel"
[ "$server" = 1 ] && echo "  release:  https://gitworkshop.dev/allod.me/relay.ngit.dev/allod/releases" >&2
[ "$images" = 1 ] && echo "  images:   $NCONTAINER/<image>:$version" >&2
[ "$android" = 1 ] && echo "  android:  https://zapstore.dev/apps/$ANDROID_APP" >&2
exit 0
