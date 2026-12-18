#!/bin/sh
# Prepares and (re)starts timecostmore on the server. Safe to run on every deploy (CI does).
#   - generates the secrets once and keeps them in .env here (mode 600); ANTHROPIC_API_KEY, if passed in the
#     environment, is written there too (otherwise `ai` senders are shown unfiltered)
#   - makes the WhatsApp bridge config and its registration with Tuwunel
#   - starts or updates every container (images timecostmore-sieve/-web must already be loaded)
set -eu
cd "$(dirname "$0")"

umask 077
touch .env
keep() { grep -q "^$1=" .env || printf '%s=%s\n' "$1" "$2" >> .env; }
keep SERVER_NAME timecostmore.internal
keep SIEVE_MATRIX_REGISTRATION_TOKEN "$(openssl rand -hex 32)"
keep SIEVE_SECRET_KEY "$(openssl rand -hex 32)"     # Matrix passwords derive from it: never change it
keep SIEVE_BRIDGE_SECRET "$(openssl rand -hex 32)"
if [ -n "${ANTHROPIC_API_KEY:-}" ]; then
  sed -i '/^ANTHROPIC_API_KEY=/d' .env
  printf 'ANTHROPIC_API_KEY=%s\n' "$ANTHROPIC_API_KEY" >> .env
fi
env_value() { sed -n "s/^$1=//p" .env | tail -n 1; }
SERVER_NAME=$(env_value SERVER_NAME)
SIEVE_BRIDGE_SECRET=$(env_value SIEVE_BRIDGE_SECRET)
export SERVER_NAME SIEVE_BRIDGE_SECRET
umask 022

mkdir -p data/whatsapp data/appservices
bridge() { docker compose run --rm --no-deps -T "$@"; }

# First run of the bridge image writes its example config; then set ours (again on every run, idempotent).
[ -f data/whatsapp/config.yaml ] || bridge mautrix-whatsapp
bridge -e SERVER_NAME -e SIEVE_BRIDGE_SECRET --entrypoint yq mautrix-whatsapp -I4 e -i '
  .homeserver.address = "http://tuwunel:8008" |
  .homeserver.domain = strenv(SERVER_NAME) |
  .appservice.address = "http://mautrix-whatsapp:29318" |
  .appservice.hostname = "0.0.0.0" |
  .database.type = "sqlite3-fk-wal" |
  .database.uri = "file:/data/mautrix-whatsapp.db?_txlock=immediate" |
  .bridge.permissions = {strenv(SERVER_NAME): "user"} |
  .provisioning.shared_secret = strenv(SIEVE_BRIDGE_SECRET) |
  .encryption.allow = false
' /data/config.yaml
# Second run generates registration.yaml (and the tokens in config.yaml); Tuwunel loads it from data/appservices.
[ -f data/whatsapp/registration.yaml ] || bridge mautrix-whatsapp
before=$(cat data/appservices/whatsapp.yaml 2>/dev/null | sha256sum)
bridge -v "$PWD/data/appservices:/appservices" --entrypoint sh mautrix-whatsapp -c \
  'cp /data/registration.yaml /appservices/whatsapp.yaml && chmod 644 /appservices/whatsapp.yaml'

docker compose up -d --no-build --remove-orphans
# Tuwunel reads appservice registrations at startup only.
if [ "$before" != "$(sha256sum < data/appservices/whatsapp.yaml)" ]; then
  docker compose restart tuwunel mautrix-whatsapp >/dev/null
fi
docker compose ps --format 'table {{.Service}}\t{{.Status}}'
