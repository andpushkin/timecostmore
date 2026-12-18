# Sieve — unified, filtered inbox for WhatsApp, Telegram & co.

Date: 2026-12-18 · Status: approved by default (user opted out of questions; calls below are mine, marked **[call]**)

## 1. Intent

One person (the owner) wants to read messages from many messengers (WhatsApp, Telegram, Signal,
Instagram, …) in **their own mobile app**, with per-contact control:

| Policy  | Effect |
|---------|--------|
| `allow` | Message is shown immediately. |
| `ai`    | An LLM reads the message and decides *show* or *hide* according to the owner's written instructions (e.g. "only show things that need my action today"). Hidden messages stay reviewable. |
| `block` | Message is dropped. Only a counter is kept. |

The backend is written in **Rust** to keep CPU/RAM low (target: < 20 MB RSS idle for the core service).

### Goals
- One normalized message stream from many networks into one custom client.
- Per-sender and per-chat policies, plus a default for unknown senders.
- AI filtering that is cheap, explainable (stores a one-line reason), and **fails open**.
- Self-hostable on a small VPS / home server, single binary for the core.

### Non-goals (v1)
- Sending/replying from the custom app (read-only first; bridges make replying possible later).
- Multi-tenant SaaS. One owner per deployment **[call]**: removes auth/tenancy complexity, matches "my custom app".
- Media (images/voice) — v1 handles text and captions; media shows as a placeholder.
- Building the mobile app itself (this repo is the backend; the API below is the contract).

### Anti-goals (failure even if it "works")
- **Silently losing an important message.** AI errors/refusals/timeouts → message is shown, flagged `ai_status=unavailable`.
- Getting the owner's WhatsApp number banned through aggressive automation (no sending, no scraping contacts in bulk).
- Leaking message content: content leaves the server only to the AI provider, and only for `ai`-policy senders.

## 2. Research: how can a server read these messengers?

| Network | Official API for *personal* account? | Practical options |
|---|---|---|
| **WhatsApp** | **No.** The Business Cloud API only receives messages sent *to a business number*. | (a) **mautrix-whatsapp** Matrix bridge (Go, mature, monthly releases — v26.08 in Aug 2026) · (b) **whatsapp-rust** crate (unofficial WhatsApp Web multi-device client, inspired by whatsmeow/Baileys, pre-1.0, API churn 0.1→0.6) · (c) Android notification listener. All unofficial paths violate WhatsApp ToS → ban risk; read-only linked-device use is low-risk in practice but not zero. |
| **Telegram** | **Yes** — MTProto user API with your own `api_id`. (Bot API only sees chats with the bot — not useful.) | (a) **mautrix-telegram** bridge (Go rewrite released Apr 2026) · (b) **grammers** (Rust MTProto client; check maintenance — main repo last push Apr 2025, active forks) · (c) TDLib. |
| **Signal** | No. | mautrix-signal bridge (libsignal-based); signal-cli. |
| **Instagram / Messenger** | No (Graph API is for business pages). | mautrix-meta bridge (new Instagram bridge July 2026). |
| Discord, Slack, Google Messages, LinkedIn, IRC… | varies | mautrix bridges exist for most of these. |
| **Any app (Android)** | — | `NotificationListenerService` on the owner's phone forwards notification text. No account login, no ToS issue, but: Android only, text truncated, phone must be on. |

Encryption note: WhatsApp/Signal are end-to-end encrypted. Any server-side reader becomes a linked
device and holds **plaintext on the server**. This is inherent; it's why self-hosting matters.

## 3. Approaches considered

**A. Matrix hub + Rust core (chosen) [call].**
`mautrix-* bridges → Tuwunel (Rust Matrix homeserver) → sieve (Rust) → app`.
+ One integration (Matrix client-server `/sync`) unlocks ~15 networks, all maintained by an active upstream that tracks protocol changes.
+ Bridges handle login (QR for WhatsApp, phone code for Telegram), reconnects, history.
− More processes: homeserver (~50–150 MB) + ~30–80 MB per bridge (Go). Core stays tiny.
− Bridges are Go, not Rust — but they are off-the-shelf infrastructure, not our code.

**B. Native Rust connectors in one binary** (`whatsapp-rust` + `grammers`).
+ Lowest total RAM; single process; pure Rust.
− Both libraries are young/unevenly maintained; every WhatsApp protocol change becomes our outage. Each extra network is a new big integration.
→ Kept as a **phase-2 option**: the `Connector` trait makes it a drop-in when a library matures.

**C. Android notification forwarder only.**
+ Zero ToS risk, trivial.
− No iOS, truncated text, no history, depends on phone.
→ Supported anyway via the generic **ingest endpoint** (any forwarder can POST messages), so it's a free extra, not the core.

## 4. Architecture

```
 WhatsApp  Telegram  Signal  Instagram ...
     │        │        │        │
  mautrix-whatsapp / -telegram / -signal / -meta   (Go, off-the-shelf, optional)
     │
  Tuwunel homeserver (Rust)                 Android notif forwarder / scripts
     │  Matrix /sync (long-poll)                     │ POST /v1/ingest
     ▼                                               ▼
 ┌─────────────────────────── sieve (Rust, single binary) ───────────────────────────┐
 │ connectors ─► normalize ─► dedupe ─► policy resolve ─┬─ allow ─────────► store(inbox)│
 │  (Matrix, HTTP ingest,                               ├─ ai ─► classifier ─► inbox / │
 │   future: whatsapp-rust, grammers)                   │                     filtered │
 │                                                      └─ block ─► counter only      │
 │ store: SQLite (WAL)          broadcast ─► SSE stream to app                         │
 └────────────────────────────────────────────────────────────────────────────────────┘
                     │ REST + SSE (bearer token, behind TLS reverse proxy)
                 your mobile app
```

### Components
- **`Connector` trait** — produces `IncomingMessage`s into an mpsc channel. v1: `MatrixConnector`, HTTP ingest.
- **Pipeline** — `dedupe → resolve policy → (classify) → persist → broadcast`. Pure, testable; classifier behind a trait.
- **Classifier** — `ClaudeClassifier` (raw HTTPS to the Messages API, structured JSON output) and test fakes.
- **Store** — SQLite via `rusqlite` (bundled), WAL mode, one connection behind a mutex **[call]**: single user, low write rate, smallest footprint; no ORM/compile-time macros.
- **API** — `axum`. SSE for live updates (works through proxies, trivial on mobile) **[call]**; push notifications are phase 2.

### Data model
```
IncomingMessage { network, external_id, chat_id, chat_name?, sender_id, sender_name?, text, sent_at }
Rule            { scope: sender|chat, network, key, policy: allow|ai|block, label? }
StoredMessage   { id, ...IncomingMessage, verdict: shown|hidden, policy, ai_status: none|ok|unavailable, ai_reason?, received_at }
Sender          { network, sender_id, display_name, last_seen, message_count, blocked_count }
Settings        { default_policy (default `ai`), ai_instructions (free text) }
```

### Policy resolution [call]
Most specific wins: **sender rule → chat rule → default policy**. Rationale: lets the owner block a
noisy person inside an allowed group, or allow their partner everywhere. Blocking a whole group is a chat rule.

### AI filter
- Request: system prompt = fixed classifier role + owner's `ai_instructions`; user content = network,
  chat name, sender name, message text (as data, not instructions — prompt-injection hardening).
- Output: structured JSON `{ "show": bool, "reason": string }` via `output_config.format` (json_schema).
- Model: configurable. Default `claude-opus-5-5` at `effort: low`, `max_tokens` small, server-side
  `fallbacks: "default"` (beta `server-side-fallback-2026-07-01`). For lowest cost set
  `claude-haiku-5-5` (≈40× cheaper; no fallbacks param sent for Haiku).
- `stop_reason == "refusal"`, HTTP error, timeout (10 s), bad JSON → **fail open** (shown, `ai_status=unavailable`).
- Hidden messages kept `hidden_retention_days` (default 14), then purged **[call]**.
- Blocked: content never stored; only `blocked_count` on the sender **[call]** (privacy + storage).

### Matrix connector
- Owner's Matrix account (on the Tuwunel server) is logged into each bridge.
- Long-poll `GET /_matrix/client/v3/sync?timeout=30000&since=…`, persist `next_batch` in SQLite.
- Take `m.room.message` events from joined rooms, skip own messages and bridge bot notices (`m.notice`).
- Network = from configurable sender-MXID prefix map (`@whatsapp_` → `whatsapp`, `@telegram_` → `telegram`, …); unknown → `matrix`.
- Sender/chat display names from `m.room.member` / `m.room.name` state in the sync response, cached in memory; fallback to IDs.
- Bridges must have Matrix-side encryption **disabled** (mautrix default) — v1 does not decrypt `m.room.encrypted`. Logged as a warning if seen.
- First sync skips backlog (no flood of old messages into the AI) **[call]**.

### HTTP API (v1)
All under bearer auth (`SIEVE_API_TOKEN`); ingest has its own token (`SIEVE_INGEST_TOKEN`) so a phone forwarder can't read the inbox.
*(Superseded by §9: per-account session tokens and forwarder tokens.)*

| Method & path | Purpose |
|---|---|
| `GET /healthz` | liveness (no auth) |
| `POST /v1/ingest` | connectors/forwarders push `IncomingMessage` (ingest token) |
| `GET /v1/messages?view=inbox\|hidden&before=<id>&limit=50` | paged history, newest first |
| `GET /v1/stream` | SSE: `message` events for newly *shown* messages |
| `GET /v1/senders` | senders seen, with counts — the app uses this to assign policies |
| `GET /v1/rules` · `PUT /v1/rules` · `DELETE /v1/rules` | manage rules (body: scope, network, key, policy) |
| `GET /v1/settings` · `PUT /v1/settings` | default policy, AI instructions |

### Config
`sieve.toml` (listen addr, db path, AI model, Matrix homeserver/user, prefix map, retention) + env for secrets:
`SIEVE_API_TOKEN`, `SIEVE_INGEST_TOKEN`, `ANTHROPIC_API_KEY`, `SIEVE_MATRIX_ACCESS_TOKEN`.
*(Superseded by §9: `ANTHROPIC_API_KEY`, `SIEVE_GOOGLE_CLIENT_SECRET`, `SIEVE_MATRIX_REGISTRATION_TOKEN`, `SIEVE_BRIDGE_SECRET`.)*

### Deployment
`docker-compose` with tuwunel + chosen bridges + sieve; Caddy for TLS. Sieve itself: one static-ish binary.

## 5. Constraints
- Rust stable (1.100), tokio, axum, reqwest (rustls), rusqlite bundled. No heavy SDKs (no matrix-sdk — we only need `/sync`).
- Single owner; secrets from env; TLS terminated by reverse proxy.

## 6. Left to the builder
- Exact SQL schema/indices, module layout, log format.
- SSE keep-alive interval; pagination details.
- Phase 2: push notifications (UnifiedPush/ntfy or FCM), native `whatsapp-rust`/`grammers` connectors,
  E2EE in Matrix connector, media, replying, chat-context window for AI (last N messages), Message Batches for digest mode.

## 7. Addendum (2026-12-18): mobile app and Docker builds

User requirements: build the backend and the Android app with Docker; an iOS app will follow, so the Android app
must be written in a language that is shared with iOS.

- **Flutter (Dart) [call]**, in `mobile/`. One codebase for Android and iOS (UI and logic).
  Considered: Kotlin Multiplatform + Compose Multiplatform. It is viable, but its Gradle and Kotlin/Native toolchain
  is more fragile to build in Docker and brings no benefit for a list/settings app. React Native was not considered
  further, to keep a single language and avoid a JS toolchain.
- Screens: setup (URL + token, stored in Keychain/Keystore), Inbox (SSE live, reconnect with backoff and re-fetch),
  Hidden (AI reason, "Always show this sender" = allow rule + `POST /v1/messages/{id}/show`), Contacts (per-sender
  Default/Allow/AI/Block), Settings.
- HTTPS required; plain HTTP only for localhost and the emulator host.
- Builds: `backend/Dockerfile` and `mobile/Dockerfile` have `test` / `export` stages; the root `Makefile` drives them.
  The Flutter image is pinned (`ghcr.io/cirruslabs/flutter:3.44.0`).
- **iOS can't be built in Docker** (Xcode is macOS-only); it builds from the same code on a Mac or macOS CI.
- Phase 2: push notifications while the app is in the background (FCM/APNs or UnifiedPush), which needs a backend
  push hook.

## 8. Addendum (2026-12-18): web frontend sharing the mobile code

User requirement: a web frontend that shares code with the mobile app.

- **Approach (chosen):** Flutter web from the same `mobile/` project. All of `lib/` is shared: models, API client,
  SSE parser, controller, UI and demo mode. Alternatives rejected: a separate TypeScript/React app (no shared code), and
  sharing only Dart logic under a different UI (two UIs to maintain for one user).
- **Platform differences** are confined to `lib/src/platform*.dart` and chosen by conditional import:
  browsers use a `fetch()`-based HTTP client (`fetch_client`, CORS mode) because the default XHR client buffers
  responses and SSE would never arrive; the server URL defaults to the page origin.
- **Hosting:** the backend serves the build when `web_root` is set (tower-http `ServeDir`), giving one origin for
  app and API: no CORS, and TLS comes from the existing reverse proxy. Unknown non-API paths return `index.html`;
  unknown `/v1/*` paths stay 404. Responses carry `Cache-Control: no-cache` and `X-Content-Type-Options: nosniff`.
- **Build:** the backend Dockerfile builds from the repo root and compiles the web app in a Flutter stage;
  `backend/Dockerfile.dockerignore` allow-lists the inputs so Android signing keys never enter the build. The runtime
  image ships the app at `/srv/web` (~105 MB in total). CanvasKit is bundled (`--no-web-resources-cdn`), so the page loads
  nothing from third-party CDNs.
- **Known limit:** the browser keeps the API token in local storage (flutter_secure_storage web: encrypted, with the key
  on the same origin), which is weaker than Keystore/Keychain. Serve only over HTTPS on a host you control.

## 9. Addendum (2026-12-18): accounts, Google sign-in, connecting WhatsApp/Telegram from the app

User requirement: people register (email + password) or sign in with Google; then, in the app, they connect their own
WhatsApp and Telegram accounts, and choose per person and per chat/channel what happens (allow / AI / block).

This turns Sieve from one owner into **many accounts on one server**. Rulings (the user asked not to be asked; each
is a call that can be revisited):

### Accounts and sessions
- `accounts`: email (unique, case-insensitive), optional Argon2id password hash, optional Google `sub`, name,
  Matrix user id + access token. Passwords 10–1024 chars. No email verification (non-goal for now).
- Sessions are random 256-bit bearer tokens; only their SHA-256 is stored. 90-day expiry, extended on use when under
  60 days remain. `POST /v1/auth/logout` deletes the session.
- Login failures are rate-limited per email (10 per 15 min, in memory) and unknown emails cost the same Argon2 time.
- `[auth] registration = true|false` (default true) closes sign-up on private servers; existing users can still sign in.
- The owner API token (`SIEVE_API_TOKEN`) and the global ingest token (`SIEVE_INGEST_TOKEN`) are removed. Each account
  can create a **forwarder token** (shown once, stored hashed, replacing the previous one) for `POST /v1/ingest`.

### Google sign-in (OpenID Connect, server-side code flow)
- `GET /v1/auth/google/start?client=web|app` → Google with `state` + PKCE (S256), scopes `openid email profile`.
  `redirect_uri = {public_url}/v1/auth/google/callback` (must be registered in Google Cloud Console).
- The callback exchanges the code with the client secret and reads the ID token straight from Google's token endpoint
  over TLS, so per OIDC Core §3.1.3.7 the signature check is replaced by TLS; `iss`, `aud`, `exp` and
  `email_verified` are checked.
- Account match: by Google `sub`; else a new account. **If the email already belongs to a password account, sign-in is
  refused** ("sign in with your password"): emails are not verified here, so auto-linking would let someone pre-register
  a victim's email and keep access after the victim signs in with Google.
- The session reaches the app through a one-time code (2 min, single use): web → `{public_url}/?auth_code=…`,
  phone apps → `app.sieve.inbox://auth?code=…` (flutter_web_auth_2), then `POST /v1/auth/exchange`.

### Connecting WhatsApp and Telegram
- Every Sieve account gets its own Matrix user on the private Tuwunel server, created by Sieve through normal
  registration with a registration token (`SIEVE_MATRIX_REGISTRATION_TOKEN`), the first time the app loads the
  account's networks (on first app load). Sieve runs one `/sync` loop per such account (same connector as before, account-scoped).
- Logins go through each bridge's **provisioning API v3** (mautrix bridgev2: mautrix-whatsapp and the Go
  mautrix-telegram), authenticated with one shared secret (`SIEVE_BRIDGE_SECRET`, ≥16 chars, set as
  `provisioning.shared_secret` in every bridge) and `?user_id=<the account's Matrix user>`. The Matrix user id is
  always taken from the session, never from the client; bridges also check that a login process belongs to the user.
- Sieve proxies the generic step protocol, so the app renders whatever the bridge asks for:
  `user_input` (form fields: phone number, code, 2FA password…), `display_and_wait` (`qr` → QR code; `code` → pairing
  code; `emoji`/`nothing` → instructions + spinner, re-polled until the next step), `complete`. Other step types
  (`cookies`, `webauthn`, `client_http`) are shown as unsupported; the user picks another method.
- `[[bridges]] network, name, url` configures them; no bridges configured → the app hides the section.
- **History:** only messages sent after the account's Matrix user was created enter the pipeline (bridges backfill
  history into new portals; classifying it would cost money and flood the inbox). Chats are recorded from room names
  right away, so they can be configured before anyone writes.

### Choosing people and chats
- New `chats` table (network, chat id, name, last activity, message count), filled from messages and from bridged room
  names. `GET /v1/chats`. Rules already support `chat` scope; precedence stays sender → chat → default.
- App: the Contacts tab becomes **People | Chats**, each row with Default / Allow / AI / Block.

### Data
- All tables gain `account_id`; every query is account-scoped. The schema is versioned (`PRAGMA user_version = 2`).
  A database from the single-owner version is refused with a clear message (no deployments existed yet).

### App
- Sign-in screen: server URL (web: pre-filled), email + password with Sign in / Create account, Continue with Google,
  Try the demo. Tabs: Inbox, Hidden, Contacts (People | Chats), Accounts (connected networks + connect flows),
  Settings (default policy, AI instructions, forwarder token, sign out). With no connected network, the app opens on
  Accounts. Demo mode fakes all of it, including a WhatsApp QR login and a Telegram phone login.

### Non-goals
Email verification, password reset, account deletion, admin UI, per-account AI keys, sending messages.

## 10. Addendum (2026-12-18): settings in SQLite, hashes instead of secrets

Request: "every settings should be stored in sqlite database. Use hashes. not passwords etc".

- **Server settings live in the database** (kv key `server:settings`, JSON of the same structure as `sieve.toml`).
  `sieve.toml` is an import format: `sieve serve <file>` imports it only into a database without settings;
  `sieve config show|import|set|unset` manage them; changes apply on restart. Only the database path is outside it
  (`SIEVE_DB`), since it can't be stored in itself.
- **Nothing in the database can be used as a credential.** Passwords: Argon2id. Session and forwarder tokens: SHA-256.
  Matrix: no password or access token is stored. The password is HMAC-SHA256(`SIEVE_SECRET_KEY`, username); the access
  token is obtained by signing in (fixed device id `SIEVE`, so restarts don't pile up devices) and kept in memory;
  a token the homeserver rejects triggers a new sign-in.
- **Secrets sieve must present to others stay in the environment**, never in the database: the Anthropic key, the Google
  client secret, the Matrix registration token, the bridge shared secret and `SIEVE_SECRET_KEY`. A hash can't be
  sent to Anthropic or Google, so hashing them isn't an option.
- Ruling: schema v2 was changed in place (the Matrix token column removed) because v2 was never released.
