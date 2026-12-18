# Sieve

[![CI](https://github.com/andrewpushkin/timecostmore/actions/workflows/ci.yml/badge.svg)](https://github.com/andrewpushkin/timecostmore/actions/workflows/ci.yml)

A self-hosted backend that collects your messages from WhatsApp, Telegram, Signal, Instagram and others,
filters them per contact, and serves them to your own app: Android, iOS and web, all built from one Flutter codebase.

| Policy  | What happens |
|---------|--------------|
| `allow` | shown immediately |
| `ai`    | Claude reads it and shows or hides it according to your instructions; hidden ones stay reviewable for 14 days |
| `block` | dropped; only a counter is kept |

Policy precedence: **sender rule → chat rule → default policy** (default `ai`). If the AI is unreachable or
refuses, the message is **shown** (`ai_status: "unavailable"`), so nothing important is lost.

Design and research: [`docs/superpowers/specs/2026-12-18-sieve-message-filter-design.md`](docs/superpowers/specs/2026-12-18-sieve-message-filter-design.md).

## How messages get in

```
WhatsApp/Telegram/… ─► mautrix bridges ─► Tuwunel (Matrix, Rust) ─► sieve (/sync) ─┐
Android notification forwarder, scripts ─────────────► POST /v1/ingest ────────────┴─► SQLite ─► your app (REST + SSE)
```

- **WhatsApp has no official API for personal accounts.** The bridge logs in as a linked device (QR code),
  which is against WhatsApp's ToS; read-only use is low-risk but not risk-free.
- Telegram's user API is official (bring your own `api_id`).
- Bridges must have Matrix-side encryption **off** (the mautrix default); sieve skips encrypted events.

## Build (Docker only)

The host needs only Docker with BuildKit. Every build runs the tests first.

```bash
make test            # backend (cargo test) + mobile (flutter analyze + flutter test)
make backend         # dist/sieve: Linux binary
make web             # dist/web: the web app (static files)
make backend-image   # sieve:latest, the distroless runtime image with the web app (~105 MB)
make apk             # dist/sieve-inbox.apk: Android app
make apk KEYSTORE=upload-keystore.jks KEYPROPS=key.properties   # release-signed APK
```

Without a keystore, the APK is signed with a debug key that is kept in the Docker build cache, so updates install over
the previous version. Use your own keystore before distributing the APK.
`key.properties`: `storeFile=upload-keystore.jks`, `storePassword=…`, `keyAlias=…`, `keyPassword=…`.

To run any Flutter command without installing Flutter: `mobile/flutterw flutter <args>`.

### CI (GitHub Actions)

`.github/workflows/ci.yml` runs on every push to `main`, on every PR, and on `v*` tags:

| Job | What |
|---|---|
| Backend + web | `cargo test`, the binary and the web app in Docker; pushes the image `ghcr.io/andrewpushkin/sieve` on push |
| Android | `flutter analyze` + `flutter test` and the signed APK in Docker |
| iOS (macOS runner, not on PRs) | unsigned device release build, and a Simulator build of the demo |
| Release | `main` updates the rolling **`demo`** pre-release (APK, iOS Simulator app, web app zip, backend binary); a `v*` tag makes a versioned release |

APK signing uses the repo secrets `ANDROID_KEYSTORE_BASE64` and `ANDROID_KEY_PROPERTIES` (with `storeFile=upload-keystore.jks`).
Every build is signed with the same key, so updates install over older versions.

**Try the demo:** install `sieve-inbox.apk` from the `demo` release and tap **Try the demo**. It uses built-in sample
WhatsApp, Telegram and Signal messages, AI decisions with reasons, and a new simulated message every ~12 s. No server is needed.

### Run the backend

```bash
cp backend/sieve.example.toml sieve.toml   # remove [matrix] to use HTTP ingest only; set listen = "0.0.0.0:8787",
                                           # and web_root = "/srv/web" to serve the web app at http://localhost:8787/
docker run --rm -p 8787:8787 -v $PWD/sieve.toml:/config/sieve.toml:ro -v sieve-data:/data \
  -e SIEVE_API_TOKEN=$(openssl rand -hex 32) -e SIEVE_INGEST_TOKEN=$(openssl rand -hex 32) \
  -e ANTHROPIC_API_KEY=... sieve:latest      # without the key, `ai` senders are shown unfiltered
```

The backend uses about 7 MB of RAM when idle.

## Mobile app (Android now, iOS later; same code as the web app)

`mobile/` is a Flutter app, so one Dart codebase serves both Android and iOS. Its tabs: **Inbox** (live),
**Hidden** (AI-filtered, with the AI's reason and an "Always show this sender" button), **Contacts** (set
Default/Allow/AI/Block per sender), and **Settings** (default policy, AI instructions, server). The token is stored in
Android Keystore or iOS Keychain. HTTPS is required, except for `localhost` and the emulator host `10.0.2.2`.

**iOS:** Apple's tools run only on macOS, so the iOS build can't run in Docker. On a Mac with Xcode,
run `cd mobile && flutter build ipa`, or use a macOS CI runner. No code changes are needed.

## Web app

The web app is the same Flutter code as the phone apps (`mobile/lib`), compiled for browsers. Only two things differ, both
in `mobile/lib/src/platform_web.dart`: HTTP goes through `fetch()` so the live stream works, and the server address
defaults to the page's own origin. The backend serves it when `web_root` is set: the Docker image ships it at
`/srv/web`, so add `web_root = "/srv/web"` to `sieve.toml`. It then lives at `/` on the same origin as the API (no CORS).
Unknown page paths return the app; unknown `/v1/*` paths stay 404. The browser keeps the token in local storage
(encrypted, but readable by anything running on that origin), so serve it only over HTTPS on a host you control.

`dist/web` (or `sieve-web.zip` from the release) also works on any static host. There, use **Try the demo**, or enter the
server URL. A server on another origin would need CORS, which sieve does not enable.

## Deploy with bridges

1. `cd deploy`, create `.env` (see the header of `docker-compose.yml`) and `sieve.toml`
   (copy `backend/sieve.example.toml`; set `[matrix] homeserver = "http://tuwunel:8008"`, `listen = "0.0.0.0:8787"`, `db_path = "/data/sieve.db"`,
   and `web_root = "/srv/web"` for the web app).
2. `docker compose up -d tuwunel`, create your Matrix user, and get its access token → `SIEVE_MATRIX_ACCESS_TOKEN`.
3. Start each bridge once to generate `bridges/<name>/config.yaml`, set the homeserver address/domain, then
   register its `registration.yaml` with Tuwunel (admin room: `!admin appservices register` with the YAML).
   Follow each bridge's current docs at docs.mau.fi; they are the source of truth.
4. `docker compose up -d`, then DM the bridge bot (`@whatsappbot:<server>`), send `login`, and scan the QR code with WhatsApp.
   For Telegram, `login` and enter your phone code.
5. Put TLS in front of port 8787 (Caddy: `sieve.example.com { reverse_proxy 127.0.0.1:8787 }`). The web app is then at
   `https://sieve.example.com/`.

## API (for the mobile app)

All `/v1/*` endpoints need `Authorization: Bearer $SIEVE_API_TOKEN`, except `/v1/ingest`, which needs `$SIEVE_INGEST_TOKEN`.

| Endpoint | |
|---|---|
| `GET /v1/messages?view=inbox\|hidden&before=<id>&limit=50` | newest first; page with `before` = last id |
| `POST /v1/messages/{id}/show` | move a hidden message to the inbox (owner overrides the AI) |
| `GET /v1/stream` | Server-Sent Events: `event: message`, data = message JSON (shown ones only) |
| `GET /v1/senders` | everyone seen, with `message_count` / `blocked_count`, so you can assign policies |
| `GET/PUT/DELETE /v1/rules` | `{"scope":"sender"\|"chat","network":"whatsapp","key":"<sender_id or chat_id>","policy":"allow"\|"ai"\|"block"}` |
| `GET/PUT /v1/settings` | `{"default_policy":"ai","ai_instructions":"Only show things that need my action today"}` |
| `POST /v1/ingest` | `{"network","external_id","chat_id","chat_name?","sender_id","sender_name?","text","sent_at"}` |
| `GET /healthz` | no auth |

## AI cost

The default model is `claude-opus-5-5` at low effort, with server-side refusal fallback. For high-volume inboxes,
set `[ai] model = "claude-haiku-5-5"` (about 40× cheaper). Only messages from `ai`-policy senders are sent to the API.
Sieve reads the key from `ANTHROPIC_API_KEY` (create one in the Claude Console).

## Roadmap

Push notifications (UnifiedPush/ntfy or FCM), native Rust connectors (`whatsapp-rust`, `grammers`) as a no-bridge
option, E2EE Matrix rooms, media, replying, and conversation context for the AI.
