#!/usr/bin/env bash
# Creates the Android release signing key, once, and pins its certificate in the repository.
#
#   scripts/android-release-key.sh [keystore path]   (default ~/.config/allod/android-release.jks)
#
# Every Allod for Android release must be signed with this key: installed apps refuse an
# update signed by anything else, and a lost key means users must uninstall and reinstall.
# Back up the keystore and its password (e.g. in a password manager) right after.
# Writes android/release-cert.sha256 (commit it); refuses to replace an existing keystore
# or a pin of another key.
set -euo pipefail
die() { echo "error: $*" >&2; exit 1; }

root=$(cd "$(dirname "$0")/.." && pwd)
ks=${1:-$HOME/.config/allod/android-release.jks}
pin=$root/android/release-cert.sha256
command -v keytool >/dev/null || die "missing keytool (JDK 17)"

# The password comes from ALLOD_ANDROID_KEYSTORE_PASSWORD, else it is asked for.
pw=${ALLOD_ANDROID_KEYSTORE_PASSWORD:-}
if [ -z "$pw" ]; then
  read -r -s -p "Keystore password (12+ characters): " pw; echo >&2
  if [ ! -e "$ks" ]; then
    read -r -s -p "Again: " pw2; echo >&2
    [ "$pw" = "$pw2" ] || die "the passwords differ"
  fi
fi
[ ${#pw} -ge 12 ] || die "use a password of at least 12 characters"
export ALLOD_KS_PW=$pw

if [ -e "$ks" ]; then
  echo "Keystore $ks exists; reading its certificate." >&2
else
  mkdir -p "$(dirname "$ks")"
  echo "Creating $ks (RSA 4096, valid 100 years)." >&2
  keytool -genkeypair -keystore "$ks" -storetype PKCS12 -alias allod -keyalg RSA -keysize 4096 \
    -validity 36500 -dname "CN=Allod, O=Allod, C=US" -storepass:env ALLOD_KS_PW -keypass:env ALLOD_KS_PW
  chmod 600 "$ks"
fi

cert=$(keytool -exportcert -keystore "$ks" -alias allod -storepass:env ALLOD_KS_PW | sha256sum | cut -d' ' -f1)
[ ${#cert} = 64 ] || die "could not read the certificate"
if [ -f "$pin" ] && [ "$(tr -d ' \n' <"$pin")" != "$cert" ]; then
  die "$pin pins another key ($(cat "$pin")); not replaced"
fi
echo "$cert" >"$pin"

cat >&2 <<EOF

Release certificate SHA-256: $cert
Written to android/release-cert.sha256: commit it.

Back up now: $ks and its password. To publish:
  export ALLOD_ANDROID_KEYSTORE=$ks
  export ALLOD_ANDROID_KEYSTORE_PASSWORD=...   # the password you just chose
EOF
