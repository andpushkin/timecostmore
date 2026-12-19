#!/bin/sh
# Turns on the AI filter with OpenRouter for the deployed Sieve (run on the server, in ~/timecostmore):
#   sh openrouter.sh
# then paste the API key when asked (not echoed, not kept in shell history).
#
# The key comes from https://openrouter.ai/keys. Sieve uses the model `openrouter/free` (whichever models are free
# right now) unless ai.openrouter_model says otherwise. Free models allow about 20 requests a minute and 50 a day
# (1000 a day once the OpenRouter account has bought $10 of credits); past that, messages are shown unfiltered.
# Free models' providers may log or train on what they receive. With ANTHROPIC_API_KEY also set, Claude is used
# instead (ai.provider = "auto"); `sieve config set ai.provider openrouter` makes OpenRouter win.
set -eu
cd "$(dirname "$0")"

printf 'OpenRouter API key: ' >&2
stty -echo 2>/dev/null || true
IFS= read -r KEY
stty echo 2>/dev/null || true
echo >&2
case "$KEY" in
  sk-or-*) ;;
  *) echo "an OpenRouter key starts with sk-or-" >&2; exit 2 ;;
esac

umask 077
grep -v '^OPENROUTER_API_KEY=' .env > .env.new || true
printf 'OPENROUTER_API_KEY=%s\n' "$KEY" >> .env.new
mv .env.new .env

docker compose up -d --no-deps --force-recreate sieve >/dev/null
for i in $(seq 1 30); do
  line=$(docker compose logs --since 2m sieve 2>&1 | grep -m1 -E 'AI filter enabled|senders will be shown' || true)
  [ -n "$line" ] && break
  sleep 1
done
echo "${line:-sieve did not report its AI filter; check: docker compose logs sieve}" | sed 's/.*Z *//' >&2
