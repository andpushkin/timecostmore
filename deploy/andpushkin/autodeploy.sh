#!/bin/sh
# Deploys timecostmore on this server when `main` on GitHub moves. GitHub Actions (ci.yml) builds and publishes the
# images; the "Deploy" workflow then starts this (systemd service timecostmore-deploy, one run at a time). A timer
# also checks every 10 minutes. The server builds nothing: it has 951 MB of RAM and a small, throttled CPU.
# Logs: journalctl -u timecostmore-deploy
#   ~/timecostmore/src        git checkout of the public repository (compose files, setup.sh)
#   ~/timecostmore            compose project, copied from src/deploy/andpushkin; data/ and .env stay
#   ~/timecostmore/.deployed  commit that is live
#   ~/timecostmore/.paused    if present, deploys are skipped (see below)
set -eu
APP=$HOME/timecostmore
SRC=$APP/src
BACKEND_URL=https://timecostmorebackend.andpushkin.com
IMAGES=ghcr.io/andpushkin
# `echo reason > ~/timecostmore/.paused` stops deploys (the live site keeps running); delete the file to resume.
[ -e "$APP/.paused" ] && { echo "deploys paused: $(cat "$APP/.paused")"; exit 0; }

# Loops until main stops moving, so a push made during a build is deployed right after it.
while :; do
cd "$SRC"
git fetch -q origin main
NEW=$(git rev-parse origin/main)
[ "$NEW" = "$(cat "$APP/.deployed" 2>/dev/null)" ] && exit 0

# First the web site, then the backend; both are replaced only once both are here. Until CI has published this
# commit's images there is nothing to do: the Deploy workflow starts this again when it has.
if ! { docker pull -q "$IMAGES/sieve-web:sha-$NEW" && docker pull -q "$IMAGES/sieve-backend:sha-$NEW"; } >/dev/null; then
  echo "images for $NEW are not published yet (CI still running or failed); still serving $(cat "$APP/.deployed" 2>/dev/null || echo nothing)"
  exit 0
fi
echo "deploying $NEW"
git checkout -q --force --detach "$NEW"
docker tag "$IMAGES/sieve-web:sha-$NEW" timecostmore-web:latest
docker tag "$IMAGES/sieve-backend:sha-$NEW" timecostmore-sieve:latest

rsync -a --delete --exclude /data --exclude /.env --exclude /src --exclude /.deployed --exclude /.paused \
  deploy/andpushkin/ "$APP/"
# Keep the installed systemd units in step with the repo.
for unit in timecostmore-deploy.service timecostmore-deploy.timer; do
  if ! cmp -s "deploy/andpushkin/systemd/$unit" "/etc/systemd/system/$unit"; then
    sudo cp "deploy/andpushkin/systemd/$unit" /etc/systemd/system/ && sudo systemctl daemon-reload
  fi
done
sh "$APP/setup.sh"
echo "$NEW" > "$APP/.deployed"

# Keep only the live images.
docker images --format '{{.Repository}}:{{.Tag}}' | grep -E "^$IMAGES/sieve-(web|backend):" \
  | grep -v ":sha-$NEW$" | xargs -r docker rmi >/dev/null 2>&1 || true
docker image prune -f >/dev/null
sleep 5
curl -fsS --retry 6 --retry-delay 5 --retry-all-errors "$BACKEND_URL/healthz" >/dev/null
echo "deployed $NEW"
done
