#!/bin/sh
# Turns on Google sign-in for the deployed Sieve (run on the server, in ~/timecostmore):
#   sh google-signin.sh 1234-abc.apps.googleusercontent.com
# then paste the client secret when asked (not echoed, not kept in shell history).
#
# The OAuth client comes from Google Cloud Console (APIs & Services → Credentials → Create credentials → OAuth
# client ID), type "Web application", with this authorized redirect URI:
#   https://timecostmorebackend.andpushkin.com/v1/auth/google/callback
# One client serves the web app and the phone apps.
set -eu
cd "$(dirname "$0")"
CLIENT_ID=${1:-}
case "$CLIENT_ID" in
  *.apps.googleusercontent.com) ;;
  *) echo "usage: sh google-signin.sh <client id>.apps.googleusercontent.com" >&2; exit 2 ;;
esac

printf 'Client secret: ' >&2
stty -echo 2>/dev/null || true
IFS= read -r SECRET
stty echo 2>/dev/null || true
echo >&2
[ -n "$SECRET" ] || { echo "no secret given" >&2; exit 2; }

# The secret goes in .env (mode 600) before the setting: sieve refuses to start with [auth.google] and no secret.
umask 077
grep -v '^SIEVE_GOOGLE_CLIENT_SECRET=' .env > .env.new || true
printf 'SIEVE_GOOGLE_CLIENT_SECRET=%s\n' "$SECRET" >> .env.new
mv .env.new .env

docker compose exec -T sieve sieve config set auth.google "{\"client_id\":\"$CLIENT_ID\"}"
docker compose up -d --no-deps --force-recreate sieve

for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do
  p=$(curl -fsS https://timecostmorebackend.andpushkin.com/v1/auth/providers 2>/dev/null || true)
  case "$p" in *'"google":true'*) echo "Google sign-in is on: $p"; exit 0 ;; esac
  sleep 2
done
echo "sieve did not report Google sign-in; see: docker compose logs --tail 30 sieve" >&2
exit 1
