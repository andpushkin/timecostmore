#!/bin/sh
# One-time setup of automatic deploys on the server (run there as ubuntu, needs sudo):
#   sh install.sh            prints the deploy key to add to GitHub, clones, installs the systemd timer
# The key is read-only and only for this repo: add it under Settings → Deploy keys (or `gh repo deploy-key add`).
set -eu
APP=$HOME/timecostmore
KEY=$HOME/.ssh/timecostmore_deploy
mkdir -p "$APP"
[ -f "$KEY" ] || ssh-keygen -q -t ed25519 -N '' -C 'timecostmore-server-read' -f "$KEY"
if ! grep -q 'Host github-timecostmore' "$HOME/.ssh/config" 2>/dev/null; then
  printf 'Host github-timecostmore\n  HostName github.com\n  User git\n  IdentityFile %s\n  IdentitiesOnly yes\n' "$KEY" >> "$HOME/.ssh/config"
  chmod 600 "$HOME/.ssh/config"
fi
# GitHub's published host key (docs.github.com, "GitHub's SSH key fingerprints").
GH_KEY='github.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl'
grep -qF "$GH_KEY" "$HOME/.ssh/known_hosts" 2>/dev/null || echo "$GH_KEY" >> "$HOME/.ssh/known_hosts"
echo "deploy key (read-only): $(cat "$KEY.pub")"
if [ ! -d "$APP/src/.git" ]; then
  git clone -q git@github-timecostmore:andpushkin/timecostmore.git "$APP/src" || {
    echo "clone failed: add the key above to the repository's deploy keys, then run this again"; exit 1; }
fi
cp "$APP/src/deploy/andpushkin/autodeploy.sh" "$APP/autodeploy.sh"
sudo cp "$APP/src/deploy/andpushkin/systemd/timecostmore-deploy.service" "$APP/src/deploy/andpushkin/systemd/timecostmore-deploy.timer" /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now timecostmore-deploy.timer
echo "installed: every minute the server checks main and deploys it (journalctl -u timecostmore-deploy -f)"
