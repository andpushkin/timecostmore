# Sieve

[![CI](https://github.com/andpushkin/timecostmore/actions/workflows/ci.yml/badge.svg)](https://github.com/andpushkin/timecostmore/actions/workflows/ci.yml)

A self-hosted backend that collects your messages from WhatsApp, Telegram, Signal, Instagram and others,
filters them per contact, and serves them to your own app: Android, iOS and web, all built from one Flutter codebase.

People create an account (email and password, or Google), connect their WhatsApp and Telegram from the app, and choose
per person or per chat/channel what happens to its messages. Each account sees only its own messages and rules.

| Policy  | What happens |
|---------|--------------|
| `allow` | shown immediately |
| `ai`    | Claude reads it and shows or hides it according to your instructions; hidden ones stay reviewable for 14 days |
| `block` | dropped; only a counter is kept |

Policy precedence: **sender rule → chat rule → default policy** (default `ai`). If the AI is unreachable or
refuses, the message is **shown** (`ai_status: "unavailable"`), so nothing important is lost.

**Group chats** aren't checked message by message: their messages show at once, and once the chat has been quiet
for an hour, or at the latest 4 hours (or 1 or 2, set per chat) after the first message waiting, the AI writes a short
summary of what was said and rates its urgency. While the owner doesn't open the chat, each summary waits longer
(8 h, 16 h, 24 h, 48 h, then a week, counted from the first message waiting); opening the chat starts over.
Reading a chat in WhatsApp or Telegram itself counts too: the bridges run with double puppeting (they act as the
account's own Matrix user), so the phone's read receipts mark the chat read in Sieve, and messages typed on the phone
show as the owner's own.

**Chat order:** the chats you look at most come first. Each time you open a chat in Sieve or read it on the phone in
the last week (once per 30 minutes) counts as 3 hours of recency on top of the time of its latest message, up to 24
looks. A chat you check daily stays above a busy channel you never open, while one quiet for days drops back. A chat can be switched back to
checking each message. Every chat also has a **notify** level: every message, medium and high urgency, high only, or
never (defaults: direct chats every message, groups high only). Messages waiting for a summary never notify on their
own. Whether a chat is a group comes from the bridge (`com.beeper.room_type`), else from its messages.
Notifications show in the web app while it is open (browser notifications) and arrive on Android as push
notifications (Firebase), even with the app closed.

Design and research: [`docs/superpowers/specs/2026-12-18-sieve-message-filter-design.md`](docs/superpowers/specs/2026-12-18-sieve-message-filter-design.md).

## How messages get in

```
WhatsApp/Telegram/… ─► mautrix bridges ─► Tuwunel (Matrix, Rust) ─► sieve (/sync) ─┐
Android notification forwarder, scripts ─────────────► POST /v1/ingest ────────────┴─► SQLite ─► your app (REST + SSE)
```

- **WhatsApp has no official API for personal accounts.** The bridge logs in as a linked device (QR code),
  which is against WhatsApp's ToS; read-only use is low-risk but not risk-free.
- Telegram's user API is official; the bridge brings its own `api_id`.
- Only messages that arrive after an account connects are filtered; older history is not imported.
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

`.github/workflows/ci.yml` runs on every push to `main`, on version tags and on pull requests (and by hand). It
tests and builds, and publishes the images the server deploys (see "Deploy to andpushkin.com").

Builds are cached between runs: Docker layers in GitHub's cache, and Rust compilation in **sccache** (a compiler cache
like ccache, for rustc and the C in bundled SQLite) with the downloaded crates, carried in and out of the Docker builds
with `reproducible-containers/buildkit-cache-dance` (warm: tests 86→64 s, release binary 89→30 s). Gradle's cache is
not carried: copying it took longer than it saved. Locally the same Dockerfiles cache in BuildKit's cache mounts.

| Job | What |
|---|---|
| Backend + web | `cargo test`, the binary and the web app in Docker; pushes the images `ghcr.io/andpushkin/sieve-web` and `ghcr.io/andpushkin/sieve-backend` on push |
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
  -e ANTHROPIC_API_KEY=... sieve:latest      # without the key, `ai` senders are shown unfiltered
```

Open the app (or `http://localhost:8787/`) and create an account. Without `[matrix]` and `[[bridges]]`, messages
come in only through `POST /v1/ingest` with a forwarder token (Settings → New forwarder token).

A database from the earlier single-user version is refused at startup ("move it aside"): its data has no account to
belong to.

### Settings and secrets

**All settings live in the SQLite database** (`SIEVE_DB`, `/data/sieve.db` in the image). `sieve.toml` is only an
import format: a mounted `/config/sieve.toml` is imported into a database that has no settings yet, and ignored
afterwards (with a warning if it differs). To change settings later:

```bash
docker compose exec sieve sieve config show
docker compose exec sieve sieve config set ai.model claude-haiku-5-5
docker compose exec sieve sieve config set auth.registration false
docker compose exec sieve sieve config import /config/sieve.toml   # replace everything with the file
docker compose restart sieve                                       # settings apply on restart
```

Values are JSON or plain text; whole sections work too
(`sieve config set bridges '[{"network":"whatsapp","name":"WhatsApp","url":"http://mautrix-whatsapp:29318"}]'`).
Typos and wrong types are refused.

**The database holds hashes, not secrets.** Account passwords are Argon2id hashes. Session tokens and forwarder tokens
are SHA-256 hashes (the app gets the token once). Each account's Matrix password is derived with HMAC-SHA256 from
`SIEVE_SECRET_KEY` and never stored. Matrix access tokens are kept in memory and fetched again by signing in after a
restart. The secrets sieve has to *send* to other services can't be hashes, so they come only from the environment
and are never written to the database: `ANTHROPIC_API_KEY`, `SIEVE_GOOGLE_CLIENT_SECRET`,
`SIEVE_MATRIX_REGISTRATION_TOKEN`, `SIEVE_BRIDGE_SECRET`, `SIEVE_SECRET_KEY`. WhatsApp and Telegram sessions are kept by
the bridges in their own databases.

The backend uses about 7 MB of RAM when idle.

## Mobile app (Android now, iOS later; same code as the web app)

`mobile/` is a Flutter app, so one Dart codebase serves both Android and iOS. It opens on **sign in**: email and
password (or **Create an account**), **Continue with Google**, or **Try the demo**. The web app at `/` shows only
**Sign in with Google**; `/test` shows the full sign-in. It looks like WhatsApp: on a phone one screen at a time with
the sections at the bottom; on a computer (900 px and wider) like WhatsApp Web, the sections on the left edge, the chat
list (search; All / Unread; filters by messenger and by direct or group chats, which combine, apply at once and are remembered on the device) and the open chat beside it; drag the border between them to resize the list (remembered; a double click goes back to the automatic width). Its sections:

- **Messages** (live) is one list of chats like a messenger's: avatar, name, latest message, time and unread count,
  the most recent first (chats holding only hidden messages come last). A chat opens as a conversation (bubbles by
  day, names in groups, your replies on the right) with **all** its messages and a box to answer at the bottom: the
  reply goes out through the connected WhatsApp/Telegram account as you (the account's Matrix user writes into the
  bridged room). Messages the AI hid fold into one row ("2 messages hidden by AI · reason · Show"); a tap shows them
  in place, each with the AI's reason and "Always show this sender". In a summarized group each AI summary stands in
  for the messages it covers; a tap shows them all. Photos and videos show in their bubbles (a tap opens a photo
  full screen, a video or file in the browser), and every chat and contact names its network (WhatsApp, Telegram).
  Chats sent in through `/v1/ingest` can't be answered. Opening a
  chat marks it read.
- **Contacts**: **People** and **Chats** (groups and channels), each set to Default/Allow/AI/Block. A person's rule
  wins over their chat's rule. Each person and chat can also have its own **AI prompt**: when the AI decides, it gets
  the account's instructions (Settings), then the chat's prompt, then the person's (most specific last).
- **Accounts**: connect WhatsApp (QR code or pairing code) and Telegram (phone number, code, 2FA password, or QR) and
  disconnect them. A new account opens here.
- **Settings**: default policy, AI instructions, how many earlier messages the AI sees, forwarder token, sign out.
  With a new message the AI also gets the latest messages of the same chat (default 3, up to 10, or none), oldest
  first and each cut to 500 characters, so a short reply like "OK, 7 works" is read in context. They are marked as
  untrusted text, like the message itself.

The server address is built in and never shown or editable: `flutter build … --dart-define=SIEVE_SERVER=https://…`
(default `https://timecostmorebackend.andpushkin.com`). The Google button appears only when the server offers Google
sign-in. A super account viewing another account sees everything but no buttons that would change it.

The session token is stored in Android Keystore or iOS Keychain. HTTPS is required, except for `localhost` and the
emulator host `10.0.2.2`. Google sign-in opens a browser tab and returns to the app via `app.sieve.inbox://auth`.

**iOS:** Apple's tools run only on macOS, so the iOS build can't run in Docker. On a Mac with Xcode,
run `cd mobile && flutter build ipa`, or use a macOS CI runner. No code changes are needed.

## Web app

The web app is the same Flutter code as the phone apps (`mobile/lib`), compiled for browsers. Only two things differ, both
in `mobile/lib/src/platform_web.dart`: HTTP goes through `fetch()` so the live stream works, and the server address is
the build-time `SIEVE_SERVER`, or else the page's own origin. The backend serves it when `web_root` is set: the Docker image ships it at
`/srv/web`, so add `web_root = "/srv/web"` to `sieve.toml`. It then lives at `/` on the same origin as the API (no CORS).
Unknown page paths return the app; unknown `/v1/*` paths stay 404. The browser keeps the session token in local storage
(encrypted, but readable by anything running on that origin), so serve it only over HTTPS on a host you control.

`dist/web` (or `sieve-web.zip` from the release) also works on any static host when built with `SIEVE_SERVER` pointing at
the backend, whose `web_url` must then be that page's address (CORS); otherwise use **Try the demo**.

## Deploy with bridges

1. `cd deploy`, create `.env` (see the header of `docker-compose.yml`) and `sieve.toml` (copy
   `backend/sieve.example.toml`; set `listen = "0.0.0.0:8787"` and `public_url`). It's imported into the database on
   first start; see "Settings and secrets" for changing settings later.
2. Start each bridge once (`docker compose up mautrix-whatsapp`, then the same for `mautrix-telegram`) to generate
   `bridges/<name>/config.yaml`, then edit it:
   ```yaml
   homeserver:
     address: http://tuwunel:8008
     domain: example.com          # = SERVER_NAME
   appservice:
     address: http://mautrix-whatsapp:29318   # telegram: http://mautrix-telegram:29317
     hostname: 0.0.0.0
   bridge:
     permissions:
       "example.com": user        # sieve's per-account Matrix users live here
   provisioning:
     shared_secret: <SIEVE_BRIDGE_SECRET>
   ```
   Keep encryption off (the default). Register each `registration.yaml` with Tuwunel (admin room:
   `!admin appservices register` with the YAML). docs.mau.fi is the source of truth for bridge settings.
3. `docker compose up -d`.
4. Put TLS in front of port 8787. Waiting for a QR scan holds a request open for up to about two minutes, so allow
   that: Caddy needs nothing extra (`sieve.example.com { reverse_proxy 127.0.0.1:8787 }`); for nginx set
   `proxy_read_timeout 180s; proxy_buffering off;`. The web app is then at `https://sieve.example.com/`.
5. Everyone signs in and connects their own WhatsApp/Telegram from **Accounts**. Sieve creates a private Matrix user
   for each account on first use and logs it in to the bridges through their provisioning API; nobody needs a
   Matrix client.

### Deploy to andpushkin.com

Live at https://timecostmore.andpushkin.com (the web app; signed out it offers only "Sign in with Google") and
https://timecostmorebackend.andpushkin.com (API; the phone apps use this address). https://timecostmore.andpushkin.com/test
is the same app with the email and password sign-in too (for the super account); it is linked from nowhere. The backend's
`web_url` (set by `setup.sh`) sends the browser back to `/` after Google, signed in. `deploy/andpushkin/` holds the server's compose project: Tuwunel, the WhatsApp bridge, sieve
and the web app (nginx, built with `SIEVE_SERVER` = the backend address; the backend's `web_url` lets that page call
it). Caddy and TLS come from the `andpushkin` repo, whose `caddy/Caddyfile` routes both names to these containers over
its Docker network.

- **Deploy**: push to `main`. CI (`.github/workflows/ci.yml`) tests, then builds and publishes the web site image
  `ghcr.io/andpushkin/sieve-web` and then the backend image `ghcr.io/andpushkin/sieve-backend`, both tagged
  `sha-<commit>`. When CI passes, the `Deploy` workflow makes one SSH call that starts
  `timecostmore-deploy.service`; the server (`deploy/andpushkin/autodeploy.sh`) pulls the web site image, then the
  backend image, and only then replaces both (`setup.sh`) and checks `/healthz`. If CI failed there are no images,
  and the previous version keeps serving. A timer also checks every 10 minutes, in case an event is lost.
  Log: `journalctl -u timecostmore-deploy -f` on the server; live commit: `~/timecostmore/.deployed`.
- **The server builds nothing**: it is a free Oracle micro VM with 951 MB of RAM and a throttled CPU (74 % steal
  under load). Building there took over 3 hours and slowed the other sites; the same build takes minutes on GitHub.
  It swaps only to zram (2.8 GB, zstd, `/etc/systemd/zram-generator.conf` with `zram-size = ram * 3`;
  `vm.swappiness=180`; no disk swap). For a build on a small machine, the backend Dockerfile takes
  `CARGO_BUILD_JOBS=1`, `CARGO_PROFILE_RELEASE_LTO=false` and `CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16` (Rust then
  fits in 700 MB instead of ~1.3 GB); Flutter web needs ~1.8 GB whatever the flags.
- **Pause**: `echo reason > ~/timecostmore/.paused` stops deploys (the live site keeps running); delete it to resume.
- **Trigger key**: secret `DEPLOY_TRIGGER_KEY`; its public half is in the server's `~/.ssh/authorized_keys` with
  `command="sudo systemctl start --no-block timecostmore-deploy.service",restrict`, so it can do nothing else.
- **One-time install** (done on ssh.andpushkin.com): copy `deploy/andpushkin/install.sh` there and run it (clones
  the repository into `~/timecostmore/src`, installs the service and timer).
- **Secrets** are generated on the server on first deploy and stay in `~/timecostmore/.env` (mode 600). The AI filter
  needs `ANTHROPIC_API_KEY` or `OPENROUTER_API_KEY`: for OpenRouter's free tier run `sh openrouter.sh` in
  `~/timecostmore` (asks for the key, restarts sieve); for Claude, add the key to `.env` and run
  `docker compose up -d sieve`.
- **Settings**: `docker compose exec sieve sieve config show|set …` in `~/timecostmore`.
- **Telegram** runs once the bridge has an API ID and hash: at https://my.telegram.org → API development tools, create
  an app (platform "Other") and, in `~/timecostmore` on the server, run `sh telegram.sh` and enter its api_id and
  api_hash. That stores them in `.env` (with `COMPOSE_PROFILES=telegram`, which starts the `mautrix-telegram` service),
  and `setup.sh` configures and registers the bridge and adds Telegram to sieve's `bridges`. One API app serves every
  account; each person connects their own Telegram in the app (phone number and code, 2FA password, or QR code).
- Cloudflare proxies both names and ends a request after 100 s; the app treats that (HTTP 524) during a QR wait as
  "still waiting" and asks again.

### Google sign-in

In Google Cloud Console, create an OAuth client of type **Web application** with the redirect URI
`{public_url}/v1/auth/google/callback`. Put its client ID in `[auth.google] client_id` and its secret in
`SIEVE_GOOGLE_CLIENT_SECRET`. The same client serves the web app and the phone apps. On the andpushkin.com server
(redirect URI `https://timecostmorebackend.andpushkin.com/v1/auth/google/callback`), in `~/timecostmore`:
`sh google-signin.sh <client id>` asks for the secret, stores both and restarts sieve. An email that already has a
password account can't sign in with Google (so nobody can take over an account by registering its address with
Google first); there's no email verification for password accounts, so set `registration = false` once everyone is in.

### Push notifications (Android)

The Android app gets pushes through Firebase Cloud Messaging, even when it is closed. Whatever passes a chat's
"notify" setting is pushed (a group message waiting for its summary isn't; the summary may be); a newer
notification for a chat replaces the older one. The app has no Firebase file built in: it fetches the settings from
the server after sign-in, asks Android for permission to notify, and registers the phone. Signing out unregisters it.
Notification text (chat name, sender, message or summary) passes through Google's servers.

To turn it on, in the Firebase console create a project, add an Android app with package `app.sieve.sieve_inbox`,
download its `google-services.json`, and under Project settings > Service accounts generate a private key. Then, on
the server: `sh firebase.sh service-account.json google-services.json` (both go into `.env` as
`SIEVE_FCM_SERVICE_ACCOUNT` and `SIEVE_FCM_GOOGLE_SERVICES`, the JSON or base64 of it). Without them the server
answers `GET /v1/push/config` with 404 and the app says push is off.

### Super account

A super account signs in with email and password and can list every account and open any of them **read-only**
(Settings → All accounts; a banner says whose account you are looking at, with "Back to my account"). Such a view
session refuses every change, lasts 12 hours at most and is logged. Only an account with a password can be one.
Make it on the server: `sieve admin add <email>` reads the password from stdin (for an existing account, an empty line
keeps its password); `sieve admin remove <email>` and `sieve admin list` undo and show. On the andpushkin.com server, in
`~/timecostmore`: `sh super-account.sh <email>` asks for the password without echoing it.

## API (for the mobile app)

`/v1/*` endpoints need `Authorization: Bearer <session token>` from sign-in, except the sign-in endpoints themselves
and `/v1/ingest`, which takes the account's forwarder token instead.

| Endpoint | |
|---|---|
| `GET /v1/auth/providers` | `{"registration":true,"google":false}` |
| `POST /v1/auth/register` | `{"email","password","name?"}` → `{"token","account"}`; password 10+ characters |
| `POST /v1/auth/login` | `{"email","password"}` → `{"token","account"}`; 10 failures per 15 min lock the email |
| `GET /v1/auth/google/start?client=web\|app` | redirects to Google; comes back with a one-time code |
| `POST /v1/auth/exchange` | `{"code"}` → `{"token","account"}` |
| `POST /v1/auth/logout`, `GET /v1/me` | end this session; who am I |
| `GET /v1/prompts`, `PUT /v1/prompts` | AI prompts per sender or chat: `{"scope":"sender\|chat","network","key","instructions"}`; empty `instructions` removes one; at most 4000 characters |
| `GET /v1/admin/accounts` | super account only: every account |
| `POST /v1/admin/accounts/{id}/view` | super account only: `{"token","account"}`, a 12-hour read-only session in that account |
| `POST /v1/ingest-token` | new forwarder token (the old one stops working) |
| `GET /v1/messages?view=inbox\|hidden&before=<id>&limit=50` | newest first; page with `before` = last id |
| `POST /v1/messages/{id}/show` | move a hidden message to the inbox (overrides the AI) |
| `GET /v1/conversations?view=inbox\|hidden\|all` | chats ranked by how often the owner looked at them this week and how recent they are: each view counts as 3 h of recency, up to 24 (`all`: chats with a visible message first; `last` is the latest visible message, else the latest hidden one): `{"network","chat_id","chat_name","last":<message>,"count","hidden","unread","views","group","digest_hours","notify","digest"}`; `views`: looks this week (opened in Sieve, or read on the phone; one per 30 min); `digest` is the latest summary or null |
| `GET /v1/digests?network=…&chat_id=…&before=<id>&limit=50` | a chat's summaries, newest first: `{"id","summary","urgency":"low\|medium\|high","from_id","to_id","count","created_at"}`, covering the `count` messages from `from_id` to `to_id` |
| `PUT /v1/chat-settings` | `{"network","chat_id","digest_hours":0\|1\|2\|4,"notify":"all\|medium\|high\|never"}`; `digest_hours` 0 = the AI checks each message |
| `GET /v1/messages?network=…&chat_id=…` | one chat's messages (with `view`, `before`, `limit`); the inbox includes your replies (`"verdict":"sent"`), `view=all` every message, hidden ones too |
| `POST /v1/conversations/read` | `{"network","chat_id","last_id"}`: read up to that message |
| `POST /v1/conversations/view` | `{"network","chat_id"}`: the owner opened the chat (counts toward its rank once per 30 min); answers `{"views"}` for this week |
| `POST /v1/messages/{id}/reply` | `{"text":"On my way"}`: answer in the message's chat, as you; 200 with the stored reply when sent, 400 for a message not from a connected account or empty/over 4000 characters, 503 while still connecting |
| `GET /v1/messages/{id}/media` | The photo, video, voice message or file a bridged message carries, fetched from the homeserver as the account's Matrix user (`?thumb=1`: a picture at most 800 px, a video's preview frame); 404 when it has none |
| `GET /v1/push/config` | Firebase settings for the Android app `{"api_key","app_id","sender_id","project_id"}`; 404 when the server doesn't push |
| `POST /v1/push-tokens`, `DELETE /v1/push-tokens` | `{"token","platform":"android"}`: this phone gets pushes for the account / stops |
| `GET /v1/stream` | Server-Sent Events: `event: message` (message JSON) and `event: digest` (a new summary); each has `"notify"`: whether it deserves a notification under the chat's setting |
| `GET /v1/senders`, `GET /v1/chats` | everyone and every chat seen, so you can assign policies |
| `GET/PUT/DELETE /v1/rules` | `{"scope":"sender"\|"chat","network":"whatsapp","key":"<sender_id or chat_id>","policy":"allow"\|"ai"\|"block"}` |
| `GET/PUT /v1/settings` | `{"default_policy":"ai","ai_instructions":"Only show things that need my action today","ai_context":3}`; `ai_context` (0–10, default 3) is how many earlier messages of the chat the AI sees |
| `GET /v1/networks` | bridges with `available` and this account's connected `logins` |
| `GET /v1/networks/{net}/flows` | ways to connect (e.g. `qr`, `phone`) |
| `POST /v1/networks/{net}/login/start/{flow}` | first step (mautrix provisioning v3 step JSON + `login_id`) |
| `POST /v1/networks/{net}/login/{login_id}/{step_id}/user_input\|display_and_wait` | answer a step / wait for the next |
| `POST /v1/networks/{net}/login/{login_id}/cancel`, `DELETE /v1/networks/{net}/logins/{id}` | abandon a sign-in; disconnect |
| `POST /v1/ingest` | `{"network","external_id","chat_id","chat_name?","sender_id","sender_name?","text","sent_at"}` |
| `GET /healthz` | no auth |

## AI provider and cost

Only messages from `ai`-policy senders go to the AI. Group chats are summarized together: when one is due, all of
the account's group chats that are due go in one request (more only for very busy accounts); requests come at most
every 5 minutes and usually far less often, which leaves most of the free tier's daily limit for direct messages. `[ai] provider = "auto"` (the default) uses Claude when
`ANTHROPIC_API_KEY` is set, otherwise OpenRouter when `OPENROUTER_API_KEY` is set, otherwise no AI (those messages
are shown, marked "AI filter unavailable"). `provider = "anthropic"` or `"openrouter"` picks one.

- **Claude**: the default model is `claude-opus-5-5` at low effort, with server-side refusal fallback. For
  high-volume inboxes, set `[ai] model = "claude-haiku-5-5"` (about 40× cheaper). Key: Claude Console.
- **OpenRouter free tier**: `[ai] openrouter_model = "openrouter/free"` (the default) routes each request to one of
  the models that are free at the moment and support the answer's JSON schema; a specific `…:free` model ID works
  too. Free use is rate-limited, about 20 requests a minute and 50 a day (1000 a day once the account has bought $10
  of credits); past the limit, messages are shown unfiltered. Free models' providers may log or train on the
  messages they receive. Key: https://openrouter.ai/keys.

## Roadmap

Push notifications on iOS (APNs), native Rust connectors (`whatsapp-rust`, `grammers`)
as a no-bridge option, E2EE Matrix rooms, media.

## License

Copyright (C) 2026 Andrei Pushkin. Sieve is free software under the GNU Affero General Public License, version 3
(`AGPL-3.0-only`): see [LICENSE](LICENSE). If you run a modified version as a network service, you must offer its
users the source code of that version.
