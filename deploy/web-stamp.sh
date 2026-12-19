#!/bin/sh
# Gives the built web app's code (dir in $1) addresses that change with each build: main.dart.js?v=<hash> in
# flutter_bootstrap.js, then flutter_bootstrap.js?v=<hash> in index.html. Cloudflare tells browsers to keep .js
# files for 4 hours, so with fixed names a browser kept running the old app after a deploy; index.html itself is
# not cached, so it always names the current files.
set -eu
dir=$1
hash() { sha256sum "$dir/$1" | cut -c1-12; }
sed -i "s#\"mainJsPath\":\"main.dart.js\"#\"mainJsPath\":\"main.dart.js?v=$(hash main.dart.js)\"#" "$dir/flutter_bootstrap.js"
sed -i "s#src=\"flutter_bootstrap.js\"#src=\"flutter_bootstrap.js?v=$(hash flutter_bootstrap.js)\"#" "$dir/index.html"
sh "$(dirname "$0")/web-stamp-check.sh" "$dir"
