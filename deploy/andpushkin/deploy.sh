#!/bin/sh
# Ships timecostmore to the andpushkin.com server and starts it there. Used by CI, or by hand from a machine
# with SSH access:
#   docker build -f backend/Dockerfile -t timecostmore-sieve:$TAG .
#   docker build -f backend/Dockerfile --target web-site \
#     --build-arg SIEVE_SERVER=https://timecostmorebackend.andpushkin.com -t timecostmore-web:$TAG .
#   deploy/andpushkin/deploy.sh $TAG [user@host]
# ANTHROPIC_API_KEY, if set, is stored in the server's .env (passed on stdin, never on a command line).
set -eu
TAG=$1
TARGET=${2:-ubuntu@ssh.andpushkin.com}
cd "$(dirname "$0")"

echo "shipping images $TAG"
docker save "timecostmore-sieve:$TAG" "timecostmore-web:$TAG" | gzip | ssh "$TARGET" "sh -c 'gunzip | docker load'"
ssh "$TARGET" "docker tag timecostmore-sieve:$TAG timecostmore-sieve:latest && docker tag timecostmore-web:$TAG timecostmore-web:latest"

# data/ (bridge state) and .env (secrets made by setup.sh) live only on the server.
rsync -az --delete --exclude /data --exclude /.env ./ "$TARGET:timecostmore/"
printf '%s' "${ANTHROPIC_API_KEY:-}" | ssh "$TARGET" "sh -c 'ANTHROPIC_API_KEY=\$(cat) sh timecostmore/setup.sh'"

# Keep only this deploy's images (each pair is ~200 MB on a small disk).
ssh "$TARGET" "docker images --format '{{.Repository}}:{{.Tag}}' | grep -E '^timecostmore-(sieve|web):' \
  | grep -v -e ':latest\$' -e ':$TAG\$' | xargs -r docker rmi >/dev/null; docker image prune -f >/dev/null"
