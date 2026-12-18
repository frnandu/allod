#!/usr/bin/env bash
# Publishes a release of the Allod wallet app on Nostr: Android, and the Linux desktop app for
# this machine's CPU. It is its own NIP-82 application, me.allod, next to the server's `allod`
# (scripts/publish-nostr.sh), with its own versions (android/version.properties), notes
# (android/CHANGELOG.md) and tags (android-v<version>). Signed by the Allod release key through
# ngit:
#   1. builds the Android app from the tag, signs it with the release key and checks it
#      (scripts/android-release-check.sh apk)
#   2. builds the desktop packages from the same tag (scripts/desktop-package.sh): a .deb and
#      an AppImage, platform linux-x86_64 (or linux-aarch64 on an arm64 machine)
#   3. pushes the tag to the nostr remote
#   4. publishes me.allod@<version> with the three files, also on the Zapstore relay: Zapstore
#      lists it, and the Android and desktop apps update themselves from it. Release notes:
#      the "## <version>" section of android/CHANGELOG.md.
# The first release also creates the NIP-82 app (name, icon, android/app-description.md).
#
# Usage: scripts/publish-app.sh <version> [options]
#   scripts/publish-app.sh 0.4.7
# Options:
#   --ref TAG        git tag to build from (default android-v<version>)
#   --notes TEXT     release notes instead of android/CHANGELOG.md
#   --skip-desktop   Android only, no Linux desktop packages
#   --yes            do not ask before publishing
#
# Needs: git, ngit with the Allod account (ngit account login), nak and python3 (Zapstore relay), a git remote with a nostr://
# URL, JDK 17 (with jpackage), an Android SDK with build-tools (ANDROID_HOME or
# android/local.properties), unzip, curl, dpkg-deb and fakeroot (desktop), and the release
# signing key:
#   ALLOD_ANDROID_KEYSTORE           path to the keystore (keep it out of the repository)
#   ALLOD_ANDROID_KEYSTORE_PASSWORD  its password
#   ALLOD_ANDROID_KEY_ALIAS          key alias (default allod)
#   ALLOD_ANDROID_KEY_PASSWORD       key password (default: the keystore password)
# android/release-cert.sha256 at the tag pins that key's certificate; every release must be
# signed with it, or installed apps refuse the update.
set -euo pipefail

SIGNER=${ALLOD_NOSTR_SIGNER:-allod}
RELAYS=(wss://relay.ditto.pub wss://relay.primal.net)
ZAPSTORE_RELAY=wss://relay.zapstore.dev
# Blossom servers for the release files, first one in the asset URLs (instead of the key's
# kind 10063 list, which starts with blossom.primal.net: it sends a bare
# "Content-Disposition: attachment", so browsers save the hash-named URL without an extension).
# ditto and data.haus send the file's MIME type and no Content-Disposition.
BLOSSOM=(https://blossom.ditto.pub https://blossom.data.haus https://blossom.primal.net)
APP=me.allod
ICON=https://allod.me/icon-512.png
# Screenshots for Zapstore, same as images in android/zapstore.yaml.
IMAGES=(
  https://blossom.ditto.pub/a2f0c412818ddd3bef68be3ddd8d499d3e653657ec2688bc637f001d3eead7b8.png
  https://blossom.ditto.pub/7f3175f57ec470648988bbb4000026c46acbf584dc200e5c8fd4f92dfae45f05.png
  https://blossom.ditto.pub/56b73ee7c537f42456bcbf525e70340b3bb2d483e03d7f8cfe42a1cbad7ee911.png
  https://blossom.ditto.pub/d46484a1d741a8f008ecaf93ec1fb3909330afe1e2e613c5cb512e52402cb051.png
  https://blossom.ditto.pub/f4185847178c5edc31c88d3eae23378e9888e3175a4e4f6f5a3d421ba4712c6d.png
)
# Where Zapstore reads the app's source; same as repository in android/zapstore.yaml.
REPOSITORY=https://gitworkshop.dev/npub1md8jahxf2u9fh2mlufaa3kjhshn96wm8eqyck7y99fmyd76jwynq99sxe7/relay.ngit.dev/allod
die() { echo "error: $*" >&2; exit 1; }
step() { printf '\n== %s\n' "$*" >&2; }

version='' ref='' notes='' desktop=1 yes=0
while [ $# -gt 0 ]; do
  case $1 in
    --ref) ref=${2:?--ref needs a value}; shift 2 ;;
    --notes) notes=${2:?--notes needs a value}; shift 2 ;;
    --skip-desktop) desktop=0; shift ;;
    --yes) yes=1; shift ;;
    -h|--help) sed -n '2,/^set -euo/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0 ;;
    -*) die "unknown option $1 (see --help)" ;;
    *) [ -z "$version" ] || die "one version only"; version=${1#v}; shift ;;
  esac
done
[ -n "$version" ] || die "usage: $0 <version> [options] (see --help)"
ref=${ref:-android-v$version}

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
tools=(git ngit nak python3 unzip); [ "$desktop" = 1 ] && tools+=(curl dpkg-deb fakeroot)
for t in "${tools[@]}"; do command -v "$t" >/dev/null || die "missing $t$([ "$desktop" = 1 ] && echo " (--skip-desktop leaves out the desktop packages)")"; done
# The remote with a nostr:// push URL, whatever its name (origin in an ngit clone).
nostr_remote=$(git remote -v | awk '$2 ~ /^nostr:\/\// && $3 == "(push)" { print $1; exit }')
[ -n "$nostr_remote" ] || die "no git remote with a nostr:// URL"
git show-ref --verify -q "refs/tags/$ref" || die "no git tag $ref (create it on the commit to release)"
commit=$(git rev-parse --verify -q "$ref^{commit}") || die "unknown git ref $ref"

# Fail before anything is built or published.
scripts/android-release-check.sh code "$version" >/dev/null
# Zapstore checks the APK against the source at the release tag, so the tag must carry this
# exact version and package.
app_version=$(git show "$commit:android/version.properties" 2>/dev/null | sed -n 's/^version=//p' | tr -d '[:space:]')
[ "$app_version" = "$version" ] \
  || die "android/version.properties at $ref is ${app_version:-missing}, not $version: run \`just android-version $version\`, commit, and tag that commit"
git show "$commit:android/app/build.gradle.kts" | grep -q "namespace = \"$APP\"" \
  || die "android/app/build.gradle.kts at $ref does not declare namespace \"$APP\": Zapstore would flag the APK as differing from its source"
# App and server versions are separate: the release event names its commit (the tag's, passed
# as --commit below), so an app version may share its number with a server tag v<version>.
if v_commit=$(git rev-parse -q --verify "refs/tags/v$version^{commit}") && [ "$v_commit" != "$commit" ]; then
  echo "note: server tag v$version is on other code; the release names $ref's commit ${commit:0:12}" >&2
fi
if [ -z "${ALLOD_ANDROID_KEYSTORE:-}" ] || [ ! -f "$ALLOD_ANDROID_KEYSTORE" ]; then
  die "ALLOD_ANDROID_KEYSTORE must name the Android release keystore"
fi
[ -n "${ALLOD_ANDROID_KEYSTORE_PASSWORD:-}" ] || die "ALLOD_ANDROID_KEYSTORE_PASSWORD is not set"
git cat-file -e "$commit:android/release-cert.sha256" 2>/dev/null \
  || die "android/release-cert.sha256 is missing at $ref: commit the release certificate's SHA-256 first"
if [ "$desktop" = 1 ] && ! git cat-file -e "$commit:scripts/desktop-package.sh" 2>/dev/null; then
  echo "note: $ref has no desktop app (scripts/desktop-package.sh): Android only" >&2
  desktop=0
fi
if [ -z "$notes" ]; then
  notes=$(git show "$commit:android/CHANGELOG.md" 2>/dev/null \
    | awk -v v="## $version" '$0 == v {on=1; next} on && /^## / {exit} on {print}' \
    | sed -e '/./,$!d' | tac | sed -e '/./,$!d' | tac)
  [ -n "$notes" ] || die "no \"## $version\" section in android/CHANGELOG.md at $ref (or pass --notes)"
fi
app_new=0
ngit release app view "$APP" >/dev/null 2>&1 </dev/null || app_new=1
if [ "$app_new" = 1 ]; then
  git cat-file -e "$commit:android/app-description.md" 2>/dev/null \
    || die "android/app-description.md is missing at $ref (needed to create the NIP-82 app)"
fi

work=$(mktemp -d)
trap 'git worktree remove --force "$work/src" >/dev/null 2>&1 || true; rm -rf "$work"' EXIT
git worktree add -q --detach "$work/src" "$commit"
mkdir -p "$work/dist"

step "Building the Android app $APP $version from $ref"
[ -f android/local.properties ] && cp android/local.properties "$work/src/android/local.properties"
(cd "$work/src/android" && ./gradlew --no-daemon -q clean assembleRelease >&2)
apk="$work/dist/allod-android-$version.apk"
cp "$work/src/android/app/build/outputs/apk/release/app-release.apk" "$apk"
step "Checking the APK"
platform_args=()
for p in $(bash "$work/src/scripts/android-release-check.sh" apk "$apk" "$version"); do platform_args+=(--platform "$p"); done

desktop_files=()
if [ "$desktop" = 1 ]; then
  step "Building the desktop app $APP $version from $ref"
  mapfile -t desktop_out < <(bash "$work/src/scripts/desktop-package.sh" "$work/dist")
  [ "${#desktop_out[@]}" = 3 ] || die "scripts/desktop-package.sh printed ${#desktop_out[@]} lines, not 3"
  desktop_files=("${desktop_out[0]}" "${desktop_out[1]}")
  desktop_platform=${desktop_out[2]}
  platform_args+=(--platform "$desktop_platform")
fi

cat >&2 <<EOF

About to publish on Nostr, signed by the "$SIGNER" account (public, hard to retract):
  release   $APP@$version  channel main  commit ${commit:0:12}
  platforms ${platform_args[*]//--platform /}
  files     $(cd "$work/dist" && echo *)
  git tag   push $ref to nostr
  app       $([ "$app_new" = 1 ] && echo "create NIP-82 app $APP (first release)" || echo "-")
  relays    ${RELAYS[*]}, and $ZAPSTORE_RELAY for the APK
  notes:
EOF
while IFS= read -r line; do echo "    $line"; done <<<"$notes" >&2
if [ "$yes" != 1 ]; then
  read -r -p "Publish? [y/N] " a </dev/tty
  case $a in y|Y|yes) ;; *) die "nothing published" ;; esac
fi

relay_args=()
for r in "${RELAYS[@]}"; do relay_args+=(--relay "$r"); done
blossom_args=()
for b in "${BLOSSOM[@]}"; do blossom_args+=(--blossom-server "$b"); done

step "Pushing tag $ref to the nostr remote ($nostr_remote)"
git push "$nostr_remote" "refs/tags/$ref:refs/tags/$ref" </dev/null

if [ "$app_new" = 1 ]; then
  step "Creating the NIP-82 app $APP"
  image_args=(); for i in "${IMAGES[@]}"; do image_args+=(--image "$i"); done
  ngit --signer "$SIGNER" release app init --id "$APP" --name Allod \
    --summary "Lightning wallet for your Allod node, over Nostr Wallet Connect" \
    --description-file "$work/src/android/app-description.md" \
    --icon "$ICON" "${image_args[@]}" --website https://allod.me --license MIT \
    --repository "$REPOSITORY" \
    "${platform_args[@]}" --zapstore-relay "${relay_args[@]}" </dev/null
fi

# The desktop packages need their MIME type set (the apps tell them apart by it), which only a
# manifest can do; ngit reads the APK's own platforms there. ngit takes only paths inside the
# repository there (relative to its root), so the files are staged in a git-ignored folder.
asset_args=(--file "$apk" "${platform_args[@]}")
if [ "${#desktop_files[@]}" -gt 0 ]; then
  stage=android/build/publish-$version
  rm -rf "$stage" && mkdir -p "$stage"
  trap 'git worktree remove --force "$work/src" >/dev/null 2>&1 || true; rm -rf "$work" "$root/$stage"' EXIT
  git check-ignore -q "$stage/x" || die "$stage is not ignored by git"
  cp "$apk" "${desktop_files[@]}" "$stage/"
  cat >"$stage/release-$APP.yaml" <<EOF
schema: 1
application: $APP
assets:
  - file: "$stage/$(basename "$apk")"
  - file: "$stage/$(basename "${desktop_files[0]}")"
    mime: application/vnd.debian.binary-package
    platforms: [$desktop_platform]
  - file: "$stage/$(basename "${desktop_files[1]}")"
    mime: application/vnd.appimage
    platforms: [$desktop_platform]
EOF
  asset_args=(--manifest "$stage/release-$APP.yaml")
fi
step "Publishing release $APP@$version"
ngit --signer "$SIGNER" release publish "$version" --app "$APP" --channel main --tag "$ref" \
  --commit "$commit" --notes="$notes" \
  "${asset_args[@]}" "${blossom_args[@]}" \
  --add-application-platforms \
  "${relay_args[@]}" </dev/null

# Zapstore rejects Linux assets, but its relay must see their event IDs before it can
# finish a release that references them. Send all signed events in order and allow only
# that specific rejection for Linux assets. nak exits 0 even when a relay says failed, so
# check its reply and then read the accepted events back.
step "Sending $APP@$version to the Zapstore relay"
view=$(ngit release view "$APP@$version" --json </dev/null 2>/dev/null) || die "cannot read $APP@$version back; send its events to $ZAPSTORE_RELAY by hand"
python3 -c '
import json, sys
d = json.loads(sys.argv[1])["result"]
apk = [a for a in d["assets"]
       if ["m", "application/vnd.android.package-archive"] in a["raw_event"]["tags"]]
if len(apk) != 1 or not d["release"].get("raw_event") or not d["application"].get("raw_event"):
    sys.exit("expected the application, the release and one APK asset")
events = [("app", d["application"]["raw_event"])]
events += [("apk" if a is apk[0] else "other", a["raw_event"]) for a in d["assets"]]
events.append(("release", d["release"]["raw_event"]))
for role, event in events:
    print(role, event["id"], json.dumps(event), sep="\t")
' "$view" >"$work/zapstore-events.tsv"
while IFS=$'\t' read -r role id event; do
  reply=$(printf '%s\n' "$event" | nak event "$ZAPSTORE_RELAY" 2>&1 >/dev/null) \
    || die "could not send $role event $id to $ZAPSTORE_RELAY: $reply"
  if [ "$role" = other ]; then
    grep -Fq 'failed: msg: platform must include android-arm64-v8a' <<<"$reply" \
      || die "unexpected Zapstore reply for Linux asset $id: $reply"
  else
    grep -Fq 'publishing to relay.zapstore.dev... success.' <<<"$reply" \
      || die "Zapstore did not accept $role event $id: $reply"
  fi
done <"$work/zapstore-events.tsv"

# Accepted listings may be pending while the relay downloads and checks the APK.
for role in apk release; do
  id=$(awk -F '\t' -v role="$role" '$1 == role { print $2 }' "$work/zapstore-events.tsv")
  found=0
  for attempt in {1..24}; do
    if nak req -i "$id" "$ZAPSTORE_RELAY" 2>/dev/null | grep -Fq "\"id\":\"$id\""; then
      found=1
      break
    fi
    sleep 5
  done
  [ "$found" = 1 ] || die "$role event $id is still pending on $ZAPSTORE_RELAY"
done

step "Done: $APP@$version"
echo "  zapstore: https://zapstore.dev/apps/$APP" >&2
exit 0
