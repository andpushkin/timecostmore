#!/bin/sh
# Turns on Telegram for the deployed Sieve (run on the server, in ~/timecostmore):
#   sh telegram.sh
# then type the API ID and paste the API hash when asked (the hash is not echoed, not kept in shell history).
#
# Both come from https://my.telegram.org → "API development tools": sign in with your phone number, create an app
# (any title and short name, platform "Other"), and copy "App api_id" and "App api_hash". One app serves every
# Sieve account; each person then connects their own Telegram in the app (Accounts → Telegram).
set -eu
cd "$(dirname "$0")"

printf 'API ID (digits): ' >&2
IFS= read -r API_ID
case "$API_ID" in
  ''|*[!0-9]*) echo "the API ID is a number" >&2; exit 2 ;;
esac
printf 'API hash: ' >&2
stty -echo 2>/dev/null || true
IFS= read -r API_HASH
stty echo 2>/dev/null || true
echo >&2
case "$API_HASH" in
  *[!0-9a-f]*|'') echo "the API hash is 32 hexadecimal characters" >&2; exit 2 ;;
esac
[ ${#API_HASH} -eq 32 ] || { echo "the API hash is 32 hexadecimal characters" >&2; exit 2; }

umask 077
grep -v '^TELEGRAM_API_ID=\|^TELEGRAM_API_HASH=' .env > .env.new || true
printf 'TELEGRAM_API_ID=%s\nTELEGRAM_API_HASH=%s\n' "$API_ID" "$API_HASH" >> .env.new
mv .env.new .env

sh setup.sh
echo "Telegram is on: in the app, Accounts → Telegram → Connect." >&2
