#!/bin/sh
# Checks a built web app (dir in $1) loads its code from addresses that change with each build, so a browser can't
# keep running an old app from its cache: index.html asks for flutter_bootstrap.js?v=<hash of that file>, which
# asks for main.dart.js?v=<hash of that file>. Run by backend/Dockerfile after web-stamp.sh.
set -eu
dir=$1
hash() { sha256sum "$dir/$1" | cut -c1-12; }
grep -q "src=\"flutter_bootstrap.js?v=$(hash flutter_bootstrap.js)\"" "$dir/index.html" ||
  { echo "index.html does not load flutter_bootstrap.js by its hash" >&2; exit 1; }
grep -q "\"mainJsPath\":\"main.dart.js?v=$(hash main.dart.js)\"" "$dir/flutter_bootstrap.js" ||
  { echo "flutter_bootstrap.js does not load main.dart.js by its hash" >&2; exit 1; }
echo "web app files are addressed by their hashes"
