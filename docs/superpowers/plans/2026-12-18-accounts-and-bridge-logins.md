# Accounts, Google Sign-in and Bridge Logins Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Multi-account Sieve: email/password and Google sign-in, per-account WhatsApp/Telegram connection through the bridges' provisioning API, and per-person / per-chat policies, in backend, phone apps and web app.

**Architecture:** `Db` (shared SQLite) hands out account-scoped `Store` handles, so pipeline/connector code keeps its shape. Auth (sessions, Argon2, OIDC) and a bridge-provisioning proxy are new backend modules; a `Hub` creates one Matrix user and one sync loop per account. The Flutter app gains sign-in, Accounts (login step renderer with QR) and Chats.

**Tech Stack:** Rust (axum 0.8, rusqlite, reqwest, argon2, sha2, getrandom, base64), Flutter 3.44 (http, fetch_client, flutter_secure_storage, qr_flutter, flutter_web_auth_2, web).

**Spec:** `docs/superpowers/specs/2026-12-18-sieve-message-filter-design.md` §9

## Global Constraints

- Sessions: 256-bit random, stored as SHA-256; 90-day expiry, extended when < 60 days remain.
- Passwords 10–1024 chars, Argon2id; login failures limited to 10 per email per 15 min.
- Google: PKCE S256, state TTL 10 min, one-time auth code TTL 2 min; refuse Google sign-in for an email owned by a password account.
- Bridge proxy: Matrix user id comes only from the session; shared secret ≥ 16 chars; provisioning prefix `/_matrix/provision/v3`.
- Only messages with `sent_at >= account.matrix_created_at` enter the pipeline from Matrix.
- No `Co-Authored-By`/generated-with lines in commits.
- All builds/tests runnable in Docker (`make test`).

## Review Focus

1. Cross-account leakage: account A must never read/modify B's messages, rules, chats, SSE events, bridge logins (`show_message` with B's id must 404).
2. Session token handling: expired/deleted sessions rejected; logout invalidates only that session.
3. Google callback with replayed/unknown `state`, wrong `aud`, `email_verified=false`, expired token → no session.
4. Bridge step proxy with path segments containing `/` or `..` must not reach other bridge endpoints.
5. App: display_and_wait polling stops when the user leaves the login screen (cancel sent, no leaked loops).

---

### Task 1: Multi-account store

**Files:** Modify `backend/src/store.rs`, `backend/src/model.rs`; Create `backend/src/accounts.rs`; Modify `backend/src/lib.rs`.

**Interfaces — Produces:**
- `Db::open(path)`, `Db::open_memory()`, `Db::account(id: i64) -> Store`, `Db::purge_hidden_older_than(cutoff)`.
- `Store` keeps today's methods, all scoped to `store.account_id()`; plus `list_chats() -> Vec<Chat>`, `note_chat(network, chat_id, name)`; `kv_*` namespaced per account. `Store::open_memory()` (test helper) = fresh Db with account 1.
- `model::Chat { network, chat_id, name: Option<String>, last_seen: i64, message_count: i64 }`.
- accounts.rs on `Db`: `create_account(email: Option<&str>, password_hash: Option<&str>, google_sub: Option<&str>, name: Option<&str>) -> Result<Account, CreateError::EmailTaken>`, `account_by_email`, `account_by_google_sub`, `account(id)`, `set_matrix(id, user_id, token, created_at)`, `accounts_with_matrix()`, `create_session(account) -> String`, `session_account(token) -> Option<i64>`, `delete_session(token)`, `rotate_ingest_token(account) -> String`, `ingest_account(token) -> Option<i64>`.
- `Account { id, email: Option<String>, name: Option<String>, password_hash: Option<String>, google_sub: Option<String>, matrix_user_id: Option<String>, matrix_access_token: Option<String>, matrix_created_at: Option<i64> }`.

Tests (store/accounts unit): `accounts_are_isolated` (same external id in two accounts both stored; lists, rules, settings, senders, chats, show_message across accounts), `chats_from_messages_and_names`, `legacy_schema_is_refused`, `email_unique_case_insensitive`, `sessions_roundtrip_and_expire`, `ingest_token_rotation_invalidates_old`. Existing store tests stay green unchanged except construction.

### Task 2: Pipeline + Matrix connector account-scoped

**Files:** `backend/src/pipeline.rs`, `backend/src/connectors/matrix.rs`.

**Interfaces:** `Pipeline::new(classifier)`, `process(&Store, IncomingMessage)`, `process_many(&Store, Vec<_>, n)`, `show(&Store, id)`, `subscribe() -> Receiver<(i64, StoredMessage)>`. `MatrixConfig` gains `min_ts: i64`; `extract` skips events with `origin_server_ts < min_ts`; `handle_sync` calls `store.note_chat` for joined rooms whose members include a ghost; `register_user(http, homeserver, reg_token, username) -> (user_id, access_token)` (UIAA `m.login.registration_token`, then `m.login.dummy` if still required).

Tests: pipeline tests adapted; `live_events_carry_account`; `old_history_is_skipped`; `bridged_rooms_become_chats`; `register_user_completes_token_flow` (axum mock homeserver).

### Task 3: Auth API

**Files:** Create `backend/src/auth.rs` (hashing, tokens, limiter, Google client), `backend/src/api/` (split: `mod.rs`, `auth.rs`); Modify `config.rs`, `main.rs`, `tests/api.rs`, `tests/web.rs`, `tests/signal.rs`.

**Interfaces:** `AppState { db, pipeline, auth: Arc<AuthConfig>, hub: Option<Arc<Hub>>, bridges: Arc<Bridges> }`. Routes: `GET /v1/auth/providers`, `POST /v1/auth/register`, `POST /v1/auth/login`, `POST /v1/auth/logout`, `GET /v1/me`, `POST /v1/ingest-token`, `GET /v1/auth/google/start`, `GET /v1/auth/google/callback`, `POST /v1/auth/exchange`, `GET /v1/chats`. Session middleware puts the account `Store` in request extensions. Config: `public_url`, `[auth] registration`, `[auth.google] client_id, auth_url, token_url`; secrets `SIEVE_GOOGLE_CLIENT_SECRET`, `SIEVE_MATRIX_REGISTRATION_TOKEN`, `SIEVE_BRIDGE_SECRET`.

Tests (tests/auth.rs + api.rs): register→me; duplicate email 409; short password 400; login wrong password 401, 11th failure 429; logout invalidates; registration closed 403; cross-account isolation over HTTP; forwarder token ingests into its account only; Google: full flow against mock token endpoint (start redirect has state+S256 challenge; callback → redirect with auth_code; exchange → session), bad state 400, wrong aud/unverified email refused, password-account email refused, code single-use.

### Task 4: Hub + bridge provisioning proxy

**Files:** Create `backend/src/hub.rs`, `backend/src/bridges.rs`, `backend/src/api/networks.rs`; tests `backend/tests/networks.rs`.

**Interfaces:** `Hub::new(db, pipeline, homeserver, reg_token, prefixes)`, `ensure(account_id) -> Result<String /*mxid*/>` (registers once, starts sync loop), `start_all()`. Routes: `GET /v1/networks` → `[{network, name, logins:[ids]}]`; `GET /v1/networks/{net}/flows`; `POST /v1/networks/{net}/login/start/{flow}`; `POST /v1/networks/{net}/login/{process}/{step}/{kind}` (`kind` ∈ user_input|display_and_wait|cancel); `POST /v1/networks/{net}/login/{process}/cancel`; `DELETE /v1/networks/{net}/logins/{login}`. Path segments percent-encoded; bridge errors relayed as `{error}` with the bridge's status (5xx → 502).

Tests: mock homeserver + mock bridge: networks lists logins with the account's mxid; start/step pass body and `user_id`; kinds outside the allow-list 400; segment with `/` cannot escape (encoded); unknown network 404; no hub → `GET /v1/networks` = `[]`.

### Task 5: App data layer + demo

**Files:** `mobile/lib/src/models.dart`, `api.dart`, `controller.dart`, `demo.dart`, `config_store.dart`; tests.

**Interfaces:** `SieveApi.register/login/logout/me/providers/exchangeCode/chats/networks/flows/startLogin/submitStep(net, step, kind, body)/cancelLogin/logoutNetwork/rotateIngestToken`; models `Chat`, `Network`, `LoginStep {processId, type, stepId, instructions, fields, display}`; `InboxController.chats`, `networks`, `setChatPolicy`. Demo backend implements all endpoints incl. WhatsApp QR (2 polls → complete) and Telegram phone→code→complete.

### Task 6: App UI

**Files:** `mobile/lib/src/ui/{signin_screen,accounts_screen,login_flow_screen,home_screen,app}.dart`, `platform*.dart`, Android manifest; widget tests.

Sign-in (email/password/register/Google/demo), Accounts tab with Connect → flow screen (method chooser, user_input form, QR via qr_flutter, pairing code, spinner, complete), Contacts People|Chats, Settings forwarder token + sign out; web Google redirect + `auth_code` pickup; mobile flutter_web_auth_2. Opens on Accounts when nothing is connected.

### Task 7: Deploy, docs, end-to-end

`deploy/docker-compose.yml` (secrets, Tuwunel registration token, bridge provisioning notes), `sieve.example.toml`, README, Docker builds (`make test`, `make apk`, `make backend-image`), browser e2e against the image with a mock bridge: register → connect WhatsApp (QR shown) → chats → policy.
