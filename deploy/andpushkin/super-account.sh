#!/bin/sh
# Makes (or updates) the super account of the deployed Sieve (run on the server, in ~/timecostmore):
#   sh super-account.sh admin@example.com
# then type its password when asked (not echoed, not kept in shell history). For an email that already has an
# account, an empty password keeps the current one. The super account signs in with email and password like
# anyone else; in Settings → All accounts it can open any account read-only.
set -eu
cd "$(dirname "$0")"
EMAIL=${1:-}
case "$EMAIL" in
  ?*@?*) ;;
  *) echo "usage: sh super-account.sh <email>" >&2; exit 2 ;;
esac

printf 'Password (10+ characters): ' >&2
stty -echo 2>/dev/null || true
IFS= read -r PASSWORD || true
stty echo 2>/dev/null || true
echo >&2

printf '%s\n' "$PASSWORD" | docker compose exec -T sieve sieve admin add "$EMAIL"
