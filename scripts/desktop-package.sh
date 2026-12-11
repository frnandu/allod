#!/usr/bin/env bash
# Builds the Linux desktop packages of the wallet app (android/app, Kotlin Multiplatform) for
# this computer's CPU: a Debian package and an AppImage.
#
#   scripts/desktop-package.sh <out-dir>
#
# Writes <out-dir>/allod_<version>_<arch>.deb and <out-dir>/Allod-<version>-<arch>.AppImage and
# prints their paths on stdout, the .deb first; <version> is android/version.properties. The
# NIP-82 platform (linux-x86_64 or linux-aarch64) goes to stdout as a third line.
# jpackage only builds for the OS and CPU it runs on: an arm64 package needs an arm64 machine.
#
# Needs: JDK 17+ with jpackage, dpkg-deb, fakeroot, curl. appimagetool and the AppImage runtime
# (static, so users need no libfuse2) are downloaded once, pinned by SHA-256, into
# ${ALLOD_APPIMAGE_CACHE:-~/.cache/allod-appimage}.
set -euo pipefail

APPIMAGETOOL_VERSION=1.9.1
RUNTIME_VERSION=20251108
pin() {
  case $1 in
    appimagetool-x86_64.AppImage) echo ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0 ;;
    appimagetool-aarch64.AppImage) echo f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158 ;;
    runtime-x86_64) echo 2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d ;;
    runtime-aarch64) echo 00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444 ;;
  esac
}

root=$(cd "$(dirname "$0")/.." && pwd)
die() { echo "error: $*" >&2; exit 1; }
step() { printf '\n== %s\n' "$*" >&2; }

out=${1:?usage: $0 <out-dir>}
for t in curl dpkg-deb fakeroot sha256sum; do command -v "$t" >/dev/null || die "missing $t"; done
mkdir -p "$out"
out=$(cd "$out" && pwd)
version=$(sed -n 's/^version=//p' "$root/android/version.properties" | tr -d '[:space:]')
[ -n "$version" ] || die "no version in android/version.properties"
case $(uname -m) in
  x86_64) arch=x86_64 deb_arch=amd64 ;;
  aarch64 | arm64) arch=aarch64 deb_arch=arm64 ;;
  *) die "no desktop package for $(uname -m)" ;;
esac
# As debPackageVersion in android/app/build.gradle.kts: dpkg sorts X.Y.Z~rcN before X.Y.Z.
deb_version=${version/-rc/\~rc}

cache=${ALLOD_APPIMAGE_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/allod-appimage}
mkdir -p "$cache"
fetch() { # <file> <url>
  local f=$cache/$1 want
  want=$(pin "$1")
  if [ ! -f "$f" ] || [ "$(sha256sum "$f" | cut -d' ' -f1)" != "$want" ]; then
    curl -fsSL -o "$f.part" "$2" || die "cannot download $2"
    [ "$(sha256sum "$f.part" | cut -d' ' -f1)" = "$want" ] || { rm -f "$f.part"; die "$2 does not match its pinned SHA-256"; }
    mv "$f.part" "$f"
  fi
  chmod +x "$f"
  echo "$f"
}
tool=$(fetch "appimagetool-$arch.AppImage" "https://github.com/AppImage/appimagetool/releases/download/$APPIMAGETOOL_VERSION/appimagetool-$arch.AppImage")
runtime=$(fetch "runtime-$arch" "https://github.com/AppImage/type2-runtime/releases/download/$RUNTIME_VERSION/runtime-$arch")

step "Building the desktop app $version ($arch)"
bin=$root/android/app/build/compose/binaries/main
rm -rf "$bin/deb" "$bin/app"
(cd "$root/android" && ./gradlew --no-daemon -q packageDeb packageAppImage >&2)

deb_built=$(find "$bin/deb" -maxdepth 1 -name "allod_*_$deb_arch.deb" | head -n1)
[ -n "$deb_built" ] || die "packageDeb made no allod_*_$deb_arch.deb"
[ "$(dpkg-deb --field "$deb_built" Package)" = allod ] || die "$deb_built is not package allod"
got=$(dpkg-deb --field "$deb_built" Version)
[ "${got%-*}" = "$deb_version" ] || die "$deb_built is version $got, not $deb_version"
deb=$out/allod_${version}_$deb_arch.deb
cp "$deb_built" "$deb"

step "Wrapping the AppImage"
appdir=$(mktemp -d)/Allod.AppDir
trap 'rm -rf "$(dirname "$appdir")"' EXIT
cp -a "$bin/app/Allod" "$appdir"
cat >"$appdir/AppRun" <<'EOF'
#!/bin/sh
here=$(dirname "$(readlink -f "$0")")
exec "$here/bin/Allod" "$@"
EOF
chmod +x "$appdir/AppRun"
cp "$root/android/app/desktop/allod.png" "$appdir/allod.png"
ln -s allod.png "$appdir/.DirIcon"
cat >"$appdir/allod.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Allod
Comment=Lightning wallet for your Allod node, over Nostr Wallet Connect
Exec=Allod %u
Icon=allod
Categories=Office;Finance;
Terminal=false
X-AppImage-Version=$version
EOF
appimage=$out/Allod-$version-$arch.AppImage
# Extract-and-run: appimagetool is itself an AppImage, and the build host may lack FUSE.
ARCH=$arch VERSION=$version APPIMAGE_EXTRACT_AND_RUN=1 \
  "$tool" --no-appstream --runtime-file "$runtime" "$appdir" "$appimage" >&2
# Type 2 AppImage: an ELF file with "AI" 0x02 at offset 8.
[ "$(head -c 11 "$appimage" | tail -c 3 | od -An -tx1 | tr -d ' \n')" = 414902 ] || die "$appimage is not a type 2 AppImage"

echo "$deb"
echo "$appimage"
echo "linux-$arch"
