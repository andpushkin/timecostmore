# syntax=docker/dockerfile:1.7
# Targets:
#   docker build --target test mobile                         # flutter analyze + flutter test
#   docker build --target export --output ../dist mobile      # ../dist/sieve-inbox.apk
# Release signing (optional; otherwise a persistent debug key from the build cache is used):
#   --secret id=android_keystore,src=upload-keystore.jks
#   --secret id=android_key_properties,src=key.properties     # storeFile=upload-keystore.jks
# iOS cannot be built here: Apple tooling only runs on macOS (see README).

FROM ghcr.io/cirruslabs/flutter:3.44.0 AS base
WORKDIR /app
COPY pubspec.yaml pubspec.lock ./
RUN flutter pub get
COPY . .

FROM base AS test
RUN flutter analyze && flutter test

FROM test AS build
ARG BUILD_NUMBER=1
# Debug keystore lives here; cached so every build is signed with the same key (updates install cleanly).
ENV ANDROID_USER_HOME=/android-user
RUN --mount=type=cache,target=/root/.gradle \
    --mount=type=cache,target=/android-user \
    --mount=type=secret,id=android_keystore,target=/app/android/upload-keystore.jks \
    --mount=type=secret,id=android_key_properties,target=/app/android/key.properties \
    flutter build apk --release --build-number="$BUILD_NUMBER" \
    && cp build/app/outputs/flutter-apk/app-release.apk /sieve-inbox.apk

FROM scratch AS export
COPY --from=build /sieve-inbox.apk /sieve-inbox.apk
