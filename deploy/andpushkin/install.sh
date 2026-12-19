#!/bin/sh
# One-time setup of automatic deploys on the server (run there as ubuntu, needs sudo): sh install.sh
# Clones the public repository into ~/timecostmore/src and installs the systemd service the GitHub "Deploy" workflow
# starts after CI has published main's images (plus a 10-minute fallback timer).
set -eu
APP=$HOME/timecostmore
mkdir -p "$APP"
[ -d "$APP/src/.git" ] || git clone -q https://github.com/andpushkin/timecostmore.git "$APP/src"
cp "$APP/src/deploy/andpushkin/autodeploy.sh" "$APP/autodeploy.sh"
sudo cp "$APP/src/deploy/andpushkin/systemd/timecostmore-deploy.service" "$APP/src/deploy/andpushkin/systemd/timecostmore-deploy.timer" /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now timecostmore-deploy.timer
echo "installed (journalctl -u timecostmore-deploy -f)"
