# syntax=docker/dockerfile:1.7
# Targets:
#   docker build --target test    backend            # run the test suite
#   docker build --target export  --output ../dist backend   # copy the release binary to ../dist/sieve
#   docker build                  -t sieve backend   # runtime image (default, last stage)

FROM rust:1-slim AS base
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY tests ./tests
COPY sieve.example.toml ./

FROM base AS test
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo test --locked

FROM base AS build
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked && cp target/release/sieve /sieve

FROM scratch AS export
COPY --from=build /sieve /sieve

# rustls + bundled SQLite: only libc/libgcc needed at runtime.
FROM gcr.io/distroless/cc-debian12:nonroot AS runtime
COPY --from=build /sieve /usr/local/bin/sieve
WORKDIR /data
EXPOSE 8787
ENTRYPOINT ["/usr/local/bin/sieve", "/config/sieve.toml"]
