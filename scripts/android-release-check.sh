#!/usr/bin/env bash
# Checks for the Android app's NIP-82 releases (Zapstore, in-app updates).
#
#   scripts/android-release-check.sh consistency
#       Repository only, no build tools (CI): the app's release key, identifier and version
#       code scheme match what the server side and the publish script use.
#   scripts/android-release-check.sh version
#       The app version in android/version.properties.
#   scripts/android-release-check.sh code <version>
#       The Android version code <version> gets.
#   scripts/android-release-check.sh apk <file.apk> <version>
#       A built release APK, before it is published: package me.allod, versionName <version>,
#       the version code <version> must get, signed (v2+) with exactly the certificate pinned
#       in android/release-cert.sha256, and the native ABIs it carries. Prints the NIP-82
#       platforms (android-<abi>), one per line, on stdout.
#
# Needs for `apk`: an Android SDK (ANDROID_HOME, ANDROID_SDK_ROOT or android/local.properties)
# with build-tools (aapt2, apksigner), and unzip.
set -euo pipefail

APP_ID=me.allod
root=$(cd "$(dirname "$0")/.." && pwd)
die() { echo "error: $*" >&2; exit 1; }

# Same formula as allodVersionCode() in android/app/build.gradle.kts.
version_code() {
  local v=${1#v} x y z rc
  [[ $v =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)(-rc\.?([0-9]+))?$ ]] || die "version $v is not X.Y.Z or X.Y.Z-rcN (Android needs one)"
  x=${BASH_REMATCH[1]} y=${BASH_REMATCH[2]} z=${BASH_REMATCH[3]} rc=${BASH_REMATCH[5]:-}
  ((10#$y < 100 && 10#$z < 100)) || die "minor and patch must be below 100: $v"
  ((10#$x < 2000)) || die "major version too large for an Android version code: $v"
  if [ -n "$rc" ]; then
    ((10#$rc >= 1 && 10#$rc <= 98)) || die "release candidate number must be 1..98: $v"
  else
    rc=99 # the release itself sorts after its candidates
  fi
  echo $(( ((10#$x * 100 + 10#$y) * 100 + 10#$z) * 100 + 10#$rc ))
}

consistency() {
  local gradle=$root/android/app/build.gradle.kts
  local updater=$root/android/app/src/jvmSharedMain/kotlin/net/allod/wallet/update/Updater.kt
  local release_rs=$root/crates/allod-core/src/release.rs
  local rust_key kotlin_key
  rust_key=$(sed -n 's/^ *"\([0-9a-f]\{64\}\)";$/\1/p' "$release_rs" | head -n1)
  kotlin_key=$(sed -n 's/.*const val PUBLISHER = "\([0-9a-f]\{64\}\)".*/\1/p' "$updater")
  [ -n "$rust_key" ] || die "no ALLOD_PUBLISHER key found in $release_rs"
  [ "$rust_key" = "$kotlin_key" ] || die "the app trusts release key ${kotlin_key:-none}, the server ${rust_key}: keep Updater.PUBLISHER and ALLOD_PUBLISHER the same"
  grep -q "applicationId = \"$APP_ID\"" "$gradle" || die "applicationId in $gradle is not $APP_ID (the NIP-82 app id)"
  grep -q "namespace = \"$APP_ID\"" "$gradle" || die "namespace in $gradle is not $APP_ID"
  # Zapstore lists the application ids the build files declare and flags an APK whose package
  # is not among them ("Differs from source"): Android's build files may name no other id.
  local other
  other=$(find "$root/android" \( -path '*/build' -o -name .gradle \) -prune -o -type f \( -name '*.kts' -o -name '*.gradle' -o -name 'AndroidManifest.xml' -o -name '*.properties' \) -print0 \
    | xargs -0 grep -ohE "(applicationId|namespace|appId|package)[[:space:]]*[:=(]?[[:space:]]*[\"'][A-Za-z][A-Za-z0-9_]*(\.[A-Za-z0-9_]+)+[\"']" \
    | grep -oE "[\"'][^\"']+[\"']" | tr -d "\"'" | grep -vxF "$APP_ID" | sort -u || true)
  [ -z "$other" ] || die "Android build files declare ids other than $APP_ID: $other (Zapstore would flag the APK)"
  local version_file=$root/android/version.properties app_version
  app_version=$(sed -n 's/^version=//p' "$version_file" | tr -d '[:space:]')
  [ -n "$app_version" ] || die "$version_file has no version=X.Y.Z line"
  version_code "$app_version" >/dev/null
  grep -q "const val APP_ID = \"$APP_ID\"" "$updater" || die "Updater.APP_ID must be $APP_ID"
  # The two version code formulas must agree.
  local v want
  for v in 0.4.2:40299 1.2.3-rc1:1020301 10.0.0:10000099; do
    want=${v##*:}
    [ "$(version_code "${v%%:*}")" = "$want" ] || die "version_code ${v%%:*} is not $want"
  done
  grep -q '((x \* 100 + y) \* 100 + z) \* 100 + (rc ?: 99)' "$gradle" \
    || die "allodVersionCode() in $gradle changed: update version_code() here too"
  local pin=$root/android/release-cert.sha256
  if [ -f "$pin" ]; then
    grep -qx '[0-9a-f]\{64\}' "$pin" || die "$pin must hold one lowercase hex SHA-256"
  else
    echo "note: $pin is missing; Android releases cannot be published until it exists" >&2
  fi
  echo "android release settings: consistent" >&2
}

sdk_dir() {
  local d=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}
  if [ -z "$d" ] && [ -f "$root/android/local.properties" ]; then
    d=$(sed -n 's/^sdk\.dir=//p' "$root/android/local.properties")
  fi
  if [ -z "$d" ] || [ ! -d "$d/build-tools" ]; then die "no Android SDK with build-tools (set ANDROID_HOME)"; fi
  echo "$d"
}

apk() {
  local file=$1 version=${2#v}
  [ -f "$file" ] || die "no APK at $file"
  local sdk bt badging pin want_code got_cert
  sdk=$(sdk_dir)
  bt=$(find "$sdk/build-tools" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -n1)
  if [ ! -x "$bt/aapt2" ] || [ ! -x "$bt/apksigner" ]; then die "aapt2/apksigner missing in $bt"; fi

  badging=$("$bt/aapt2" dump badging "$file") || die "aapt2 cannot read $file"
  local pkg name code
  pkg=$(sed -n "s/^package: name='\([^']*\)'.*/\1/p" <<<"$badging")
  code=$(sed -n "s/^package: .* versionCode='\([0-9]*\)'.*/\1/p" <<<"$badging")
  name=$(sed -n "s/^package: .* versionName='\([^']*\)'.*/\1/p" <<<"$badging")
  want_code=$(version_code "$version")
  [ "$pkg" = "$APP_ID" ] || die "package is $pkg, not $APP_ID"
  [ "$name" = "$version" ] || die "versionName is $name, not $version"
  [ "$code" = "$want_code" ] || die "versionCode is $code, not $want_code"
  grep -q "application-debuggable" <<<"$badging" && die "the APK is debuggable (a debug build)"

  "$bt/apksigner" verify --min-sdk-version 26 "$file" >/dev/null 2>&1 || die "the APK signature does not verify (unsigned?)"
  pin=$root/android/release-cert.sha256
  [ -f "$pin" ] || die "$pin is missing: put the release certificate's SHA-256 there (apksigner verify --print-certs)"
  got_cert=$("$bt/apksigner" verify --print-certs "$file" | sed -n 's/^Signer #1 certificate SHA-256 digest: //p')
  [ "$("$bt/apksigner" verify --print-certs "$file" | grep -c '^Signer #[0-9]* certificate SHA-256')" = 1 ] \
    || die "the APK has more than one signer"
  [ "$got_cert" = "$(tr -d ' \n' <"$pin")" ] \
    || die "the APK is signed by $got_cert, not the pinned release key $(cat "$pin"): updates would be refused"

  # NIP-82 platforms: ABIs with native code (all four for the Rust Nostr library).
  local abis
  abis=$(unzip -Z1 "$file" 'lib/*' 2>/dev/null | cut -d/ -f2 | sort -u | grep -xE 'arm64-v8a|armeabi-v7a|x86|x86_64' || true)
  [ -n "$abis" ] || die "the APK has no native code for any NIP-82 Android platform"
  grep -qx arm64-v8a <<<"$abis" || die "the APK has no arm64-v8a code (most phones)"
  echo "$APP_ID $version (code $code), signed by ${got_cert:0:16}…, ABIs: ${abis//$'\n'/ }" >&2
  while read -r abi; do echo "android-$abi"; done <<<"$abis"
}

case ${1:-} in
  consistency) consistency ;;
  version) sed -n 's/^version=//p' "$root/android/version.properties" | tr -d '[:space:]'; echo ;;
  code) [ $# = 2 ] || die "usage: $0 code <version>"; version_code "$2" ;;
  apk) [ $# = 3 ] || die "usage: $0 apk <file.apk> <version>"; apk "$2" "$3" ;;
  *) sed -n '2,/^set -euo/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; exit 2 ;;
esac
