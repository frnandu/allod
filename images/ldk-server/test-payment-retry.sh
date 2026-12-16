#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=images/ldk-server/ldk-payment-retry.sh
source "$here/ldk-payment-retry.sh"
die() { echo "$*" >&2; exit 1; }

unset LDK_PAYMENT_RETRY_TIMEOUT_SECS LDK_PAYMENT_RETRY_ATTEMPTS
setting() {
  LDK_PAYMENT_RETRY_TIMEOUT_SECS=$1 LDK_PAYMENT_RETRY_ATTEMPTS=$2 payment_retry_setting
}
reject() {
  if (setting "$1" "$2") 2>/dev/null; then
    die "accepted invalid retry options: timeout=$1 attempts=$2"
  fi
}

[[ $(payment_retry_setting) == 'payment_retry_timeout_secs = 45' ]] || die "unset default"
[[ $(setting '' '') == 'payment_retry_timeout_secs = 45' ]] || die "empty Compose default"
[[ $(setting 12 '') == 'payment_retry_timeout_secs = 12' ]] || die "timeout override"
[[ $(setting '' 3) == 'payment_retry_attempts = 3' ]] || die "attempts must replace timeout"
[[ $(setting '' 0) == 'payment_retry_attempts = 0' ]] || die "disable retries"
[[ $(setting 0 '') == 'payment_retry_timeout_secs = 0' ]] || die "zero timeout"
reject 45 3
reject 0 0
for bad in -1 1.5 05 '10s' $'1\nother = 2'; do
  reject "$bad" ''
  reject '' "$bad"
done
echo "PASS: ldk-server payment retry settings"
