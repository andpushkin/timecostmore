# Sieve

A self-hosted backend that collects your messages from WhatsApp, Telegram, Signal, Instagram and others,
filters them per contact, and serves them to your own mobile app.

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

## Run locally

```bash
cd backend
cargo test
cp sieve.example.toml sieve.toml          # remove [matrix] to use HTTP ingest only
export SIEVE_API_TOKEN=$(openssl rand -hex 32) SIEVE_INGEST_TOKEN=$(openssl rand -hex 32)
export ANTHROPIC_API_KEY=...              # optional; without it `ai` senders are shown unfiltered
cargo run --release -- sieve.toml
```

About 7 MB RSS idle, 7 MB binary.

## Deploy with bridges

1. `cd deploy`, create `.env` (see the header of `docker-compose.yml`) and `sieve.toml`
   (copy `backend/sieve.example.toml`; set `[matrix] homeserver = "http://tuwunel:8008"`, `listen = "0.0.0.0:8787"`, `db_path = "/data/sieve.db"`).
2. `docker compose up -d tuwunel`, create your Matrix user, and get its access token → `SIEVE_MATRIX_ACCESS_TOKEN`.
3. Start each bridge once to generate `bridges/<name>/config.yaml`, set the homeserver address/domain, then
   register its `registration.yaml` with Tuwunel (admin room: `!admin appservices register` with the YAML).
   Follow each bridge's current docs at docs.mau.fi; they are the source of truth.
4. `docker compose up -d`, then DM the bridge bot (`@whatsappbot:<server>`), send `login`, and scan the QR code with WhatsApp.
   For Telegram, `login` and enter your phone code.
5. Put TLS in front of port 8787 (Caddy: `sieve.example.com { reverse_proxy 127.0.0.1:8787 }`).

## API (for the mobile app)

All `/v1/*` endpoints need `Authorization: Bearer $SIEVE_API_TOKEN`, except `/v1/ingest`, which needs `$SIEVE_INGEST_TOKEN`.

| Endpoint | |
|---|---|
| `GET /v1/messages?view=inbox\|hidden&before=<id>&limit=50` | newest first; page with `before` = last id |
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
