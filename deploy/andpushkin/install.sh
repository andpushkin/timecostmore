#!/bin/sh
# One-time setup of automatic deploys on the server (run there as ubuntu, needs sudo): sh install.sh
# Needs a GitHub token for the private repo in ~/.netrc (machine github.com). Clones into ~/timecostmore/src and
# installs the systemd service the GitHub "Deploy" workflow starts on every push (plus a 10-minute fallback timer).
set -eu
APP=$HOME/timecostmore
grep -q 'machine github.com' "$HOME/.netrc" 2>/dev/null || { echo "~/.netrc has no github.com token"; exit 1; }
mkdir -p "$APP"
[ -d "$APP/src/.git" ] || git clone -q https://github.com/andpushkin/timecostmore.git "$APP/src"
cp "$APP/src/deploy/andpushkin/autodeploy.sh" "$APP/autodeploy.sh"
sudo cp "$APP/src/deploy/andpushkin/systemd/timecostmore-deploy.service" "$APP/src/deploy/andpushkin/systemd/timecostmore-deploy.timer" /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now timecostmore-deploy.timer
echo "installed (journalctl -u timecostmore-deploy -f)"
