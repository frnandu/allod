#!/usr/bin/env bash
# Render one [node] setting for ldk-server. LDK retries routes within the same payment.
# shellcheck shell=bash

payment_retry_setting() {
  local timeout=${LDK_PAYMENT_RETRY_TIMEOUT_SECS:-} attempts=${LDK_PAYMENT_RETRY_ATTEMPTS:-}
  if [ -n "$attempts" ]; then
    [ -z "$timeout" ] || die "set only one of LDK_PAYMENT_RETRY_TIMEOUT_SECS and LDK_PAYMENT_RETRY_ATTEMPTS"
    [[ "$attempts" =~ ^(0|[1-9][0-9]*)$ ]] || die "LDK_PAYMENT_RETRY_ATTEMPTS must be a non-negative integer"
    echo "payment_retry_attempts = $attempts"
  else
    # Leave room for the result within Allod's 55-second synchronous wait.
    timeout=${timeout:-45}
    [[ "$timeout" =~ ^(0|[1-9][0-9]*)$ ]] || die "LDK_PAYMENT_RETRY_TIMEOUT_SECS must be a non-negative integer"
    echo "payment_retry_timeout_secs = $timeout"
  fi
}
