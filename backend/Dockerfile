FROM rust:1-slim AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --locked

# rustls + bundled SQLite: only libc/libgcc needed at runtime.
FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=build /src/target/release/sieve /usr/local/bin/sieve
WORKDIR /data
EXPOSE 8787
ENTRYPOINT ["/usr/local/bin/sieve", "/config/sieve.toml"]
