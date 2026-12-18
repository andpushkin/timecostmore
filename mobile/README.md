# Sieve mobile app (Flutter: Android and iOS)

Client for the sieve backend. See the repository README for build commands (`make mobile-test`, `make apk`).

- `lib/src/api.dart` is the REST and SSE client, `lib/src/controller.dart` holds app state and live reconnects,
  and `lib/src/ui/` has the screens.
- Tests: `./flutterw flutter test`, which runs in Docker.
