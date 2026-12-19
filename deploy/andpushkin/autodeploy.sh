#!/bin/sh
# Builds and deploys timecostmore on this server when `main` on GitHub moves. The GitHub "Deploy" workflow starts it
# on every push (systemd service timecostmore-deploy, one run at a time); a timer also checks every 10 minutes.
# Logs: journalctl -u timecostmore-deploy
#   ~/timecostmore/src        git checkout (GitHub token in ~/.netrc)
#   ~/timecostmore            compose project, copied from src/deploy/andpushkin; data/ and .env stay
#   ~/timecostmore/.deployed  commit that is live; .failed: commit whose build failed (not retried until main moves)
#   ~/timecostmore/.paused    if present, deploys are skipped (see below)
set -eu
APP=$HOME/timecostmore
SRC=$APP/src
BACKEND_URL=https://timecostmorebackend.andpushkin.com
# `echo reason > ~/timecostmore/.paused` stops deploys (the live site keeps running); delete the file to resume.
[ -e "$APP/.paused" ] && { echo "deploys paused: $(cat "$APP/.paused")"; exit 0; }

# Loops until main stops moving, so a push made during a build is deployed right after it.
while :; do
cd "$SRC"
git fetch -q origin main
NEW=$(git rev-parse origin/main)
[ "$NEW" = "$(cat "$APP/.deployed" 2>/dev/null)" ] && exit 0
[ "$NEW" = "$(cat "$APP/.failed" 2>/dev/null)" ] && exit 0

echo "deploying $NEW"
git checkout -q --force --detach "$NEW"
# One build at a time, and cargo with one job: the server has 1 GB of RAM, and the Rust and Flutter builds running
# side by side thrashed swap for hours. The web site goes first; the sieve image then reuses its Flutter stage (same
# SIEVE_SERVER), so only Rust is left to compile.
build() { docker build --progress=plain -f backend/Dockerfile --build-arg SIEVE_SERVER=$BACKEND_URL "$@" . ; }
if ! { build --target web-site -t "timecostmore-web:$NEW" &&
       build --build-arg CARGO_BUILD_JOBS=1 -t "timecostmore-sieve:$NEW" ; }; then
  echo "$NEW" > "$APP/.failed"
  echo "build of $NEW failed; still serving $(cat "$APP/.deployed" 2>/dev/null || echo nothing)"
  exit 1
fi
docker tag "timecostmore-sieve:$NEW" timecostmore-sieve:latest
docker tag "timecostmore-web:$NEW" timecostmore-web:latest

rsync -a --delete --exclude /data --exclude /.env --exclude /src --exclude /.deployed --exclude /.failed --exclude /.paused \
  deploy/andpushkin/ "$APP/"
# Keep the installed systemd units in step with the repo.
for unit in timecostmore-deploy.service timecostmore-deploy.timer; do
  if ! cmp -s "deploy/andpushkin/systemd/$unit" "/etc/systemd/system/$unit"; then
    sudo cp "deploy/andpushkin/systemd/$unit" /etc/systemd/system/ && sudo systemctl daemon-reload
  fi
done
sh "$APP/setup.sh"
echo "$NEW" > "$APP/.deployed"
rm -f "$APP/.failed"

# Keep only the live images; the build cache stays, so the next build compiles only what changed.
docker images --format '{{.Repository}}:{{.Tag}}' | grep -E '^timecostmore-(sieve|web):' \
  | grep -v -e ':latest$' -e ":$NEW$" | xargs -r docker rmi >/dev/null
docker image prune -f >/dev/null
sleep 5
curl -fsS --retry 6 --retry-delay 5 --retry-all-errors "$BACKEND_URL/healthz" >/dev/null
echo "deployed $NEW"
done
