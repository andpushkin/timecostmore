# syntax=docker/dockerfile:1.7
# Build context is the REPO ROOT (the image also bundles the Flutter web app from mobile/).
# backend/Dockerfile.dockerignore allow-lists what enters the build (no signing keys, no build dirs).
# Targets:
#   docker build -f backend/Dockerfile --target test .                         # backend test suite
#   docker build -f backend/Dockerfile --target export --output dist .         # dist/sieve (Linux binary)
#   docker build -f backend/Dockerfile --target web-export --output dist/web . # dist/web (static web app)
#   docker build -f backend/Dockerfile --target web-site -t sieve-web \
#     --build-arg SIEVE_SERVER=https://api.example.com .                       # web app on its own host (nginx)
#   docker build -f backend/Dockerfile -t sieve .                              # runtime image (default)

# sccache: a compiler cache (like ccache) for rustc and, through the cc crate, the C in bundled SQLite. Its cache is
# the /sccache mount below; CI keeps it between runs (ci.yml, buildkit-cache-dance), so unchanged crates aren't rebuilt.
FROM scratch AS sccache-amd64
ADD --checksum=sha256:178e37c0b0d48f8f95f72b6ea9e1f2c1327be93822dc98de36d25c851dc65c80 \
    https://github.com/mozilla/sccache/releases/download/v0.21.0/sccache-v0.21.0-x86_64-unknown-linux-musl.tar.gz /sccache.tar.gz
FROM scratch AS sccache-arm64
ADD --checksum=sha256:3665b29aa28a6bf40eb13cbc559a0597822d3cf6c868015de1dacd8372266918 \
    https://github.com/mozilla/sccache/releases/download/v0.21.0/sccache-v0.21.0-aarch64-unknown-linux-musl.tar.gz /sccache.tar.gz
# TARGETARCH (amd64|arm64) is set by BuildKit.
FROM sccache-${TARGETARCH} AS sccache

FROM rust:1-slim AS base
RUN --mount=from=sccache,source=/sccache.tar.gz,target=/tmp/sccache.tar.gz \
    tar xzf /tmp/sccache.tar.gz -C /usr/local/bin --strip-components=1 --wildcards '*/sccache'
# Incremental builds can't be cached by sccache, and CI starts fresh anyway.
ENV RUSTC_WRAPPER=sccache SCCACHE_DIR=/sccache SCCACHE_CACHE_SIZE=1G CARGO_INCREMENTAL=0
WORKDIR /src
COPY backend/Cargo.toml backend/Cargo.lock ./
COPY backend/src ./src
COPY backend/tests ./tests
COPY backend/sieve.example.toml ./

FROM base AS test
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/sccache \
    --mount=type=cache,target=/src/target \
    cargo test --locked && sccache --show-stats

FROM base AS build
# Unset unless given. A small server lowers peak memory with CARGO_BUILD_JOBS=1, no LTO and more codegen units.
ARG CARGO_BUILD_JOBS
ARG CARGO_PROFILE_RELEASE_LTO
ARG CARGO_PROFILE_RELEASE_CODEGEN_UNITS
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/sccache \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked && cp target/release/sieve /sieve && sccache --show-stats

FROM scratch AS export
COPY --from=build /sieve /sieve

# The same Dart code as the Android/iOS apps, compiled for browsers.
FROM ghcr.io/cirruslabs/flutter:3.44.0 AS web
WORKDIR /app
COPY mobile/pubspec.yaml mobile/pubspec.lock ./
RUN flutter pub get
COPY mobile/lib ./lib
COPY mobile/web ./web
# Empty: the app talks to the host that serves it. Set it when another host serves the web app (then set the
# backend's web_url to that host, so the browser may call the API).
ARG SIEVE_SERVER=""
# Where the app is served, with slashes at both ends (web-site: e.g. /test/, with a Google sign-in page at /).
ARG WEB_APP_PATH=/
RUN flutter build web --release --no-web-resources-cdn --base-href "${WEB_APP_PATH}" \
      --dart-define=SIEVE_SERVER=${SIEVE_SERVER} && cp -r build/web /web

FROM scratch AS web-export
COPY --from=web /web /

# The web app alone, for a host of its own: the app at WEB_APP_PATH and, when that isn't /, a page at / with only
# "Sign in with Google" (deploy/web-landing), which leads into the app (set the backend's web_url to the app's URL).
FROM nginx:1-alpine AS web-site
ARG SIEVE_SERVER=""
ARG WEB_APP_PATH=/
COPY deploy/web-nginx.conf /etc/nginx/conf.d/default.conf
COPY deploy/web-landing/index.html /usr/share/nginx/html/index.html
RUN sed -i "s#__APP_PATH__#${WEB_APP_PATH}#g" /etc/nginx/conf.d/default.conf /usr/share/nginx/html/index.html \
 && sed -i "s#__SIEVE_SERVER__#${SIEVE_SERVER}#g" /usr/share/nginx/html/index.html
COPY --from=web /web /usr/share/nginx/html${WEB_APP_PATH}

# rustls + bundled SQLite: only libc/libgcc needed at runtime.
FROM gcr.io/distroless/cc-debian12:nonroot AS runtime
COPY --from=build /sieve /usr/local/bin/sieve
COPY --from=web /web /srv/web
WORKDIR /data
EXPOSE 8787
# Settings live in this database. /config/sieve.toml, if mounted, is imported only into a database without settings;
# afterwards: docker compose exec sieve sieve config set|show|import …
ENV SIEVE_DB=/data/sieve.db
ENTRYPOINT ["/usr/local/bin/sieve"]
CMD ["serve", "/config/sieve.toml"]
