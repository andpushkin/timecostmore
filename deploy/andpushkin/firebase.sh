#!/bin/sh
# Turns on push notifications to the Android app (run on the server, in ~/timecostmore):
#   sh firebase.sh /path/to/service-account.json /path/to/google-services.json
#
# Both files come from the Firebase console (https://console.firebase.google.com), in one project:
#   - google-services.json: Project settings > General > Your apps > the Android app with package
#     app.sieve.sieve_inbox > google-services.json. Its values are public; the app fetches them from Sieve.
#   - service-account.json: Project settings > Service accounts > Generate new private key. This one is a
#     secret: it lets its holder send pushes to the app. Delete the downloaded copy afterwards.
# They go into .env (base64), sieve restarts, and the given files are deleted.
set -eu
cd "$(dirname "$0")"
[ $# -eq 2 ] || { echo "usage: sh firebase.sh service-account.json google-services.json" >&2; exit 2; }
SA=$1
GS=$2
grep -q '"private_key"' "$SA" || { echo "$SA is not a service account key (no private_key)" >&2; exit 2; }
grep -q 'app.sieve.sieve_inbox' "$GS" || { echo "$GS has no Android app app.sieve.sieve_inbox" >&2; exit 2; }

umask 077
grep -v '^SIEVE_FCM_' .env > .env.new || true
printf 'SIEVE_FCM_SERVICE_ACCOUNT=%s\n' "$(base64 -w0 "$SA")" >> .env.new
printf 'SIEVE_FCM_GOOGLE_SERVICES=%s\n' "$(base64 -w0 "$GS")" >> .env.new
mv .env.new .env
rm -f "$SA" "$GS"

docker compose up -d --no-deps --force-recreate sieve >/dev/null
for i in $(seq 1 30); do
  line=$(docker compose logs --since 2m sieve 2>&1 | grep -m1 -E 'push notifications enabled|SIEVE_FCM|Firebase|service account|google-services' || true)
  [ -n "$line" ] && break
  sleep 1
done
echo "${line:-sieve did not report push; check: docker compose logs sieve}" | sed 's/.*Z *//' >&2
