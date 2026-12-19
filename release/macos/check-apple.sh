#!/usr/bin/env bash
# The API key and P12 are Base64-encoded, as in the desktop build workflow.
set -euo pipefail
umask 077
for name in APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD APPLE_SIGNING_IDENTITY \
            APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_P8; do
  if [[ -z "${!name:-}" ]]; then
    echo "::error::Missing $name" >&2
    exit 1
  fi
done
[[ "$APPLE_API_KEY" =~ ^[A-Z0-9]+$ ]] || { echo "::error::Invalid Apple key ID"; exit 1; }
printf '%s' "$APPLE_API_KEY_P8" | base64 --decode | openssl pkey -noout >/dev/null || {
  echo "::error::APPLE_API_KEY_P8 must be a Base64-encoded App Store Connect .p8"
  exit 1
}
identity="$(bash "$(dirname "$0")/signing-identity.sh")"
grep -Fxq "APPLE_SIGNING_IDENTITY=$APPLE_SIGNING_IDENTITY" <<< "$identity" || {
  echo "::error::APPLE_SIGNING_IDENTITY does not match APPLE_CERTIFICATE"
  exit 1
}
team="$(sed -n 's/^APPLE_TEAM_ID=//p' <<< "$identity")"
[[ "$team" =~ ^[A-Z0-9]{10}$ ]] || { echo "::error::Invalid Developer ID team"; exit 1; }
printf 'APPLE_TEAM_ID=%s\n' "$team" >> "${GITHUB_ENV:?}"
