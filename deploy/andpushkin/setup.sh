#!/bin/sh
# Prepares and (re)starts timecostmore on the server. Safe to run on every deploy (CI does).
#   - generates the secrets once and keeps them in .env here (mode 600); ANTHROPIC_API_KEY, if passed in the
#     environment, is written there too (otherwise `ai` senders are shown unfiltered)
#   - makes the WhatsApp bridge config and its registration with Tuwunel; the same for Telegram once its API ID and
#     hash are in .env (sh telegram.sh)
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
keep SIEVE_DOUBLE_PUPPET_TOKEN "$(openssl rand -hex 32)"
if [ -n "${ANTHROPIC_API_KEY:-}" ]; then
  sed -i '/^ANTHROPIC_API_KEY=/d' .env
  printf 'ANTHROPIC_API_KEY=%s\n' "$ANTHROPIC_API_KEY" >> .env
fi
env_value() { sed -n "s/^$1=//p" .env | tail -n 1; }
SERVER_NAME=$(env_value SERVER_NAME)
SIEVE_BRIDGE_SECRET=$(env_value SIEVE_BRIDGE_SECRET)
SIEVE_DOUBLE_PUPPET_TOKEN=$(env_value SIEVE_DOUBLE_PUPPET_TOKEN)
export SERVER_NAME SIEVE_BRIDGE_SECRET SIEVE_DOUBLE_PUPPET_TOKEN
umask 022

mkdir -p data/appservices
bridge() { docker compose run --rm --no-deps -T "$@"; }

# One mautrix bridgev2 bridge: the image's example config on first run, our settings on every run (idempotent),
# then its registration for Tuwunel. $1 network, $2 appservice port, $3 extra yq settings (may be empty).
setup_bridge() {
  net=$1 port=$2 extra=$3 svc=mautrix-$1
  mkdir -p "data/$net"
  [ -f "data/$net/config.yaml" ] || bridge "$svc"
  bridge -e SERVER_NAME -e SIEVE_BRIDGE_SECRET -e SIEVE_DOUBLE_PUPPET_TOKEN -e TELEGRAM_API_ID -e TELEGRAM_API_HASH --entrypoint yq "$svc" -I4 e -i "
    .homeserver.address = \"http://tuwunel:8008\" |
    .homeserver.domain = strenv(SERVER_NAME) |
    .appservice.address = \"http://$svc:$port\" |
    .appservice.hostname = \"0.0.0.0\" |
    .appservice.port = $port |
    .database.type = \"sqlite3-fk-wal\" |
    .database.uri = \"file:/data/$svc.db?_txlock=immediate\" |
    .bridge.permissions = {strenv(SERVER_NAME): \"user\"} |
    .provisioning.shared_secret = strenv(SIEVE_BRIDGE_SECRET) |
    .double_puppet.secrets = {strenv(SERVER_NAME): \"as_token:\" + strenv(SIEVE_DOUBLE_PUPPET_TOKEN)} |
    .encryption.allow = false $extra
  " /data/config.yaml
  # Second run generates registration.yaml (and the tokens in config.yaml); Tuwunel loads it from data/appservices.
  [ -f "data/$net/registration.yaml" ] || bridge "$svc"
  bridge -v "$PWD/data/appservices:/appservices" --entrypoint sh "$svc" -c \
    "cp /data/registration.yaml /appservices/$net.yaml && chmod 644 /appservices/$net.yaml"
}

# Telegram runs only once its API ID and hash are in .env (sh telegram.sh): COMPOSE_PROFILES turns the service on.
TELEGRAM_API_ID=$(env_value TELEGRAM_API_ID)
TELEGRAM_API_HASH=$(env_value TELEGRAM_API_HASH)
export TELEGRAM_API_ID TELEGRAM_API_HASH
bridges='{"network":"whatsapp","name":"WhatsApp","url":"http://mautrix-whatsapp:29318"}'
restart=mautrix-whatsapp

before=$(cat data/appservices/*.yaml 2>/dev/null | sha256sum)
# Double puppeting: the bridges act as the account's own Matrix user, so reading a chat on the phone sends its read
# receipt (sieve marks the chat read) and messages typed on the phone come from the account itself, not a contact.
# Tuwunel lets this token act as any local user (mautrix's "as_token" method; no URL, it receives nothing).
cat > data/appservices/doublepuppet.yaml <<EOF
id: doublepuppet
url: null
as_token: $SIEVE_DOUBLE_PUPPET_TOKEN
hs_token: $(printf '%s' "$SIEVE_DOUBLE_PUPPET_TOKEN" | sha256sum | cut -c1-64)
sender_localpart: doublepuppet
rate_limited: false
namespaces:
  users:
    - regex: '@.*:$(printf '%s' "$SERVER_NAME" | sed 's/\./\\./g')'
      exclusive: false
EOF
chmod 644 data/appservices/doublepuppet.yaml
setup_bridge whatsapp 29318 ""
if [ -n "$TELEGRAM_API_ID" ] && [ -n "$TELEGRAM_API_HASH" ]; then
  umask 077
  grep -q '^COMPOSE_PROFILES=telegram$' .env || { sed -i '/^COMPOSE_PROFILES=/d' .env; echo COMPOSE_PROFILES=telegram >> .env; }
  umask 022
  setup_bridge telegram 29317 "| .network.api_id = env(TELEGRAM_API_ID) | .network.api_hash = strenv(TELEGRAM_API_HASH)"
  bridges="$bridges,"'{"network":"telegram","name":"Telegram","url":"http://mautrix-telegram:29317"}'
  restart="$restart mautrix-telegram"
fi

docker compose up -d --no-build --remove-orphans
# Tuwunel reads appservice registrations at startup only.
if [ "$before" != "$(cat data/appservices/*.yaml | sha256sum)" ]; then
  docker compose restart tuwunel $restart >/dev/null
fi
# Sieve's list of bridges (kept in its database): set it when it changed, then restart sieve to apply.
if [ "[$bridges]" != "$(cat data/bridges.json 2>/dev/null)" ]; then
  docker compose exec -T sieve sieve config set bridges "[$bridges]" >/dev/null
  docker compose up -d --no-deps --force-recreate sieve
  printf '%s' "[$bridges]" > data/bridges.json
fi
# Where Google sign-in returns web users (kept in sieve's database): the app at / of the web host.
web_url=https://timecostmore.andpushkin.com
if [ "$web_url" != "$(cat data/web_url 2>/dev/null)" ]; then
  docker compose exec -T sieve sieve config set web_url "$web_url" >/dev/null
  docker compose up -d --no-deps --force-recreate sieve
  printf '%s' "$web_url" > data/web_url
fi
docker compose ps --format 'table {{.Service}}\t{{.Status}}'
