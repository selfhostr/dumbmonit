# Push relay for the mobile app

The Android and iOS apps show DumbMonit in a WebView, and a WebView has no Push API, so
a browser-style [Web Push](../notifications.md#web-push) subscription is not
possible inside the app. The push relay (`crates/push-relay`, image built from
`crates/push-relay/Dockerfile`) fills that gap. It gives the app an ordinary Web
Push endpoint and forwards every message posted to it to Firebase Cloud
Messaging (FCM) on Android, or to Apple Push Notification service (APNs) on
iOS, which wakes the phone.

DumbMonit servers need no change and no setting. To them, the relay is just
another push service: they encrypt the message (RFC 8291, `aes128gcm`), sign
the request (VAPID, RFC 8292) and post it to the endpoint the app registered.

One relay can serve **several apps**, each with its own APNs key and bundle id
and its own Firebase project. Besides DumbMonit, it also speaks the protocol of
the Plimail push relay (`/register`, `/push/:token`), so a single process and a
single hostname can replace both relays (see
[Replacing a Plimail relay](#replacing-a-plimail-relay)).

This page is for whoever runs the relay. The official one is
`https://push.selfhostr.io`. Running your own makes sense only when
you also build the app with your own Firebase project.

## How it works

1. The app gets a device token: an FCM token on Android, an APNs device token
   (hexadecimal) on iOS. It sends that token, its platform and the server's
   VAPID public key to `POST /v1/register`.
2. The relay seals these values, plus the app id, with AES-256-GCM and returns
   `https://<relay>/v1/p/<sealed>`. The app generates its own P-256 key pair
   and auth secret, then subscribes to the DumbMonit server with that endpoint,
   exactly as a browser would.
3. When an alert fires, the server posts the encrypted message to the
   endpoint. The relay opens the seal, checks that the VAPID signature was made
   with the key sealed at registration, and picks the app and the service from
   the sealed values. On Android it sends the encrypted bytes to FCM as a data
   message (`b` = the body in base64, `u` = the urgency). On iOS it sends an
   APNs alert (see [iOS payload](#ios-payload)).
4. The app decrypts the message with its private key and shows the
   notification. On iOS a Notification Service Extension does it.

The relay never holds a key that can read a notification. Only the phone can
decrypt them.

## Privacy

- **No database for DumbMonit.** Everything the relay needs travels inside the
  sealed endpoint. Rate-limit counters live in memory and reset on restart.
  Only the Plimail-compatible routes keep a small SQLite file (endpoint token,
  platform, device token, VAPID key), as the Plimail relay did.
- **No content logging.** Logs never contain message bodies, device tokens,
  sealed endpoints or request paths. They contain only status codes, error
  classes and, on the Plimail routes, 12-character hashes that let an operator
  follow one device across lines.
- **End-to-end encryption.** The relay, Google and Apple see an opaque blob,
  the size of the message, its urgency and its TTL. They do not see the title,
  the device or the alert.
- **One sender per subscription.** A push is accepted only when it is signed
  by the VAPID key sealed (or stored) at registration, so a leaked endpoint
  cannot be used to spam the phone.

## API

| Route | Purpose |
|---|---|
| `POST /v1/register` | Body `{"token": "<FCM or APNs token>", "vapid": "<server VAPID public key, base64url>", "platform": "android" or "ios", "app": "<app id>"}`. `platform` defaults to `android`, `app` to `dumbmonit`; an iOS token must be hexadecimal. Answers `200 {"endpoint": "https://<relay>/v1/p/<sealed>"}`. `400` for an invalid token or key or an unknown app, `429` above the per-IP rate. |
| `POST /v1/p/{sealed}` | A standard Web Push request (RFC 8030): `Content-Encoding: aes128gcm`, `TTL`, optional `Urgency`, `Authorization: vapid t=<JWT>, k=<key>`. Answers `201` once FCM or APNs accepts the message. |
| `GET /healthz` | `200 {"status": "ok", "fcm": true, "apns": true, "apps": ["dumbmonit", ...]}`. `fcm` and `apns` describe the `dumbmonit` app and are `false` when that service is not configured. |
| `GET /health` | `200 {"ok":true}`, the Plimail relay's health check. |

The `/v1/*` routes are served only when `RELAY_SEAL_KEYS` is set. Endpoints
sealed before apps existed carry no app id and are delivered as `dumbmonit`.

Answers from the push route:

| Status | Meaning | What the DumbMonit server does |
|---|---|---|
| `201` | Delivered to FCM or APNs | Records the success |
| `400` | Missing `TTL`, bad `Urgency`, empty body, or the service refused the message for a reason other than the token | Records the error |
| `401` | Missing or invalid VAPID signature, wrong audience, token expired or valid for more than 24 h | Records the error |
| `403` | The VAPID key is not the one sealed in this endpoint | Records the error |
| `404` | Unknown endpoint (altered, or sealed with a retired key) | Deletes the subscription |
| `410` | FCM or APNs says the token is dead (`UNREGISTERED`, `BadDeviceToken`, `Unregistered`, or an invalid token) | Deletes the subscription |
| `413` | Body over 4096 bytes, or (Android only) too large for FCM once base64-encoded (about 3 KB of body) | Records the error |
| `415` | `Content-Encoding` is not `aes128gcm` | Records the error |
| `429` | Rate limit reached (`Retry-After` set) | Records the error |
| `502` | FCM or APNs quota or outage, or the relay cannot authenticate (`Retry-After` set) | Records the error |
| `503` | The app has no service configured for this platform on this relay | Records the error |

The VAPID token's `aud` claim must equal the origin of `RELAY_PUBLIC_URL`, and
`exp` must be in the future and no more than 24 hours ahead (with one minute
of clock tolerance). DumbMonit servers sign for 12 hours.

## Configuration

### Apps

Each app has an id, a payload format, and APNs and/or FCM credentials. Apps
come from a TOML file named by `RELAY_APPS_FILE`, from the single-app variables
below, or both:

```toml
# App served by the Plimail-compatible routes (default: "plimail").
plimail_app = "plimail"

[[apps]]
id = "dumbmonit"                  # 1 to 32 characters among a-z 0-9 . _ -
# payload = "dumbmonit"           # "dumbmonit" (default) or "plimail" (default for the id "plimail")

[apps.apns]
topic = "io.selfhostr.dumbmonit"  # bundle id of the iOS app
key_file = "/run/secrets/dumbmonit/apns.p8"
key_id = "ABCDE12345"
team_id = "TEAM123456"
sandbox = false                   # default gateway; development builds need true

[apps.fcm]
service_account_file = "/run/secrets/dumbmonit/fcm.json"

[[apps]]
id = "plimail"
[apps.fcm]
service_account_file = "/run/secrets/fcm-service-account.json"
```

Unknown keys are refused, so a typo stops the relay instead of silently
disabling a service. `production_url` and `sandbox_url` (APNs) and `base_url`
(FCM) replace Apple's and Google's addresses; they exist for tests and accept
`http://` only towards the local machine.

The **payload format** is what the app's code reads:

| Format | FCM data | APNs payload |
|---|---|---|
| `dumbmonit` | `b` (base64), `u` (urgency) | `dm.enc`, `dm.enc_hdr`, alert "DumbMonit / New alert" |
| `plimail` | `p` (base64url) | `p` (base64url), alert "New mail" |

### Single-app variables

The variables of a single-app relay still work. They describe one more app:
`plimail` when `RELAY_INSTANCES` is set, `dumbmonit` otherwise, or the id in
`RELAY_ENV_APP`. An app defined both here and in the file is an error.

| Variable | Default | Meaning |
|---|---|---|
| `FCM_SERVICE_ACCOUNT_FILE` | unset | Path to the Firebase service account JSON. When set but unreadable, the relay refuses to start. |
| `APNS_KEY_PATH` or `APNS_KEY_FILE` | unset | Path to the APNs authentication key (`.p8`). When set, `APNS_KEY_ID` and `APNS_TEAM_ID` are required, and an unreadable key stops the relay. `APNS_KEY_ID`, `APNS_TEAM_ID` or `APNS_BUNDLE_ID` without a key also stops it. |
| `APNS_KEY_ID` | | Key id of the `.p8` key (10 characters). |
| `APNS_TEAM_ID` | | Apple developer team id (10 characters). |
| `APNS_TOPIC` or `APNS_BUNDLE_ID` | `io.selfhostr.dumbmonit` for the `dumbmonit` app, required otherwise | Bundle id of the iOS app. |
| `APNS_SANDBOX` | `false` | `true` sends to `api.sandbox.push.apple.com` (development builds) instead of `api.push.apple.com`. |
| `RELAY_ENV_APP` | see above | Id of the app these variables describe. |

An app without any service accepts registrations; its pushes answer `503`.

### Relay

| Variable | Default | Meaning |
|---|---|---|
| `RELAY_PUBLIC_URL` | required | Public URL of the relay, for example `https://push.example.org`. Endpoints are built from it, and its origin is the VAPID audience. With `RELAY_INSTANCES` it must be an origin, without a path. |
| `RELAY_SEAL_KEYS` | required, unless `RELAY_INSTANCES` is set | Sealing keys, `kid:base64key` separated by commas, **newest first**. Each key is 32 random bytes. Key ids use `A-Z a-z 0-9 . _ -`, at most 16 characters. Without it, the `/v1/*` routes are not served. |
| `RELAY_APPS_FILE` | unset | Path to the apps file. |
| `RELAY_LISTEN` | `0.0.0.0:$PORT`, else `0.0.0.0:8080` | Listen address. The image sets it to `0.0.0.0:8080`. |
| `PORT` | unset | Listen port when `RELAY_LISTEN` is unset (Plimail's variable). |
| `RELAY_CLIENT_IP_HEADER` | unset | Header set by your reverse proxy with the client address, for example `X-Forwarded-For` or `CF-Connecting-IP`. The relay uses the last value. Set it only behind a proxy that overwrites this header. |
| `TRUST_PROXY` | `false` | `true` is the same as `RELAY_CLIENT_IP_HEADER=X-Forwarded-For` (Plimail's variable). |
| `RELAY_RATE_REGISTER_PER_IP` | `20` | Registrations per minute per client IP on `/v1/register`. IPv6 addresses count per /64. |
| `RELAY_RATE_PUSH_PER_IP` | `600` | Pushes per minute per sending server IP on `/v1/p/*`. |
| `RELAY_RATE_PUSH_PER_ENDPOINT` | `60` | Pushes per minute per endpoint, that is per phone and server. |
| `RUST_LOG` | `info,hyper=warn,sqlx=warn` | Log filter. |

A rate set to `0` turns that limit off.

### Plimail-compatible routes

Setting `RELAY_INSTANCES` turns on the routes of the Plimail push relay, with
the same request and response bodies, status codes and error messages:

| Route | Purpose |
|---|---|
| `POST /register` | `{platform: "apns" or "fcm", deviceToken, applicationServerKey, sandbox?}` → `201 {"endpoint": "<origin>/push/<token>", "token": "<token>"}`. Registering the same device and key again returns the same endpoint. |
| `DELETE /register/{token}` | `{deviceToken}` → `204`; `404 {"error": "not found"}` for another device token. |
| `POST /push/{token}` | Web Push with VAPID and `X-Relay-Token: <instance token>` → `201`. `401` without a listed instance token (checked first), `404` unknown endpoint, `401`/`403` VAPID, `429` rate limits (`Retry-After: 60`), `400` for `TTL`, `Urgency` or `Topic`, `415` encoding, `413` above 3000 bytes, `410` (and the registration is deleted) when the device is gone, `429` when the provider throttles beyond 4 s, `502` after up to three tries with exponential backoff, `503` when the platform is not configured. |

| Variable | Default | Meaning |
|---|---|---|
| `RELAY_INSTANCES` | unset | Instances allowed to push: `name:sha256hex` pairs, comma or newline separated, the hex being `printf %s "$TOKEN" \| sha256sum`. |
| `RELAY_DB` | `./relay.sqlite` | SQLite file of the registrations. An existing Plimail file is used as is: same table, same tokens, no migration. |
| `RELAY_PLIMAIL_APP` | `plimail_app` of the file, else `plimail` | App these routes deliver for. It must have APNs or FCM, or the relay refuses to start. |
| `PLIMAIL_RATE_REGISTER_PER_MINUTE` | `10` | `/register` calls per minute per client address. |
| `PLIMAIL_RATE_PUSH_PER_INSTANCE` | `600` | Pushes per minute per instance. |
| `PLIMAIL_RATE_PUSH_PER_TOKEN` | `60` | Pushes per minute per endpoint. |
| `PLIMAIL_RATE_PUSH_PER_DEVICE` | `120` | Pushes per minute per device, whatever the instance. |

A registration's `sandbox` flag picks the APNs gateway for that device; the
app's `sandbox` setting applies to the DumbMonit routes.

### Sealing keys and rotation

Create a key with:

```sh
openssl rand -base64 32
```

Then set `RELAY_SEAL_KEYS="2026a:<key>"`.

To rotate, put the new key first and keep the old one after it:
`RELAY_SEAL_KEYS="2027a:<new>,2026a:<old>"`. New registrations use the new key,
and existing endpoints keep working. An endpoint moves to the new key each
time the app registers again, for example when notifications are turned off
and on in the app. Remove the old key only once you
accept that the remaining old endpoints answer `404`. Their servers then delete
those subscriptions, and the user has to turn notifications on again in the
app.

Losing every key has the same effect for every phone. Keep a copy of the keys
with your other secrets.

### Firebase service account

1. In the Firebase console, open the project the app is built with. Go to
   **Project settings › Service accounts** and generate a new private key.
2. Store the JSON file as a secret. Mount it read-only into the container and
   point the app's `service_account_file` (or `FCM_SERVICE_ACCOUNT_FILE`) at it.

The relay signs an OAuth2 assertion with that key, exchanges it at Google's
token endpoint for an access token, and reuses the token until shortly before
it expires.

### Apple Push Notification service

1. In the Apple developer account, create an **APNs authentication key**
   (Certificates, Identifiers & Profiles > Keys) and download the `.p8` file.
   Note its key id and your team id.
2. Mount the `.p8` file read-only and set the app's `key_file`, `key_id` and
   `team_id` (or `APNS_KEY_PATH`, `APNS_KEY_ID` and `APNS_TEAM_ID`). Use
   `sandbox = true` only with development builds of the app: a sandbox token is
   refused by the production host (`BadDeviceToken`).

One key can serve every app of the same team: list it in each app with that
app's `topic`.

The relay talks HTTP/2 to APNs with token authentication. It signs a JWT
(ES256, `iss` = team id, `kid` = key id) and reuses it for 40 minutes, since
Apple refuses tokens older than an hour and renewals more often than every
20 minutes. A TTL of `0` becomes `apns-expiration: 0` (deliver now or never).

### iOS payload

For the `dumbmonit` format, each message becomes one `alert` push to the app's
topic (priority 10, or 5 for `low` and `very-low` urgencies; the expiration
follows the Web Push `TTL`):

```json
{
  "aps": {
    "alert": { "title": "DumbMonit", "body": "New alert" },
    "mutable-content": 1,
    "sound": "default"
  },
  "dm": {
    "enc": "<base64 of the encrypted Web Push body>",
    "enc_hdr": { "Content-Encoding": "aes128gcm" }
  }
}
```

The text is generic on purpose: Apple sees it. A Notification Service
Extension in the app decrypts `dm.enc` (`aes128gcm`, RFC 8291, with the key
pair of the subscription) and replaces the title and body. If the whole
payload would exceed 4 KB, the relay sends it without `dm.enc` and
`dm.enc_hdr`: the notification still shows, with the generic text.

## Deploy

```sh
docker build -f crates/push-relay/Dockerfile -t dumbmonit-push-relay .
```

The image is `scratch` plus the static binary and the Mozilla CA bundle. It
runs as `65532:65532` and needs no writable path unless the Plimail routes
are on (then only the directory of `RELAY_DB`). A minimal Compose service:

```yaml
services:
  push-relay:
    image: dumbmonit-push-relay
    restart: unless-stopped
    read_only: true
    environment:
      RELAY_PUBLIC_URL: https://push.example.org
      RELAY_SEAL_KEYS: ${RELAY_SEAL_KEYS}
      RELAY_APPS_FILE: /run/secrets/apps.toml
      RELAY_CLIENT_IP_HEADER: X-Forwarded-For
    volumes:
      - ./secrets:/run/secrets:ro
    ports:
      - "127.0.0.1:8080:8080"
```

Put a TLS-terminating reverse proxy in front of it. DumbMonit servers only
post to public `https://` endpoints. The image has no shell or `curl`, so
check health from outside with `GET /healthz` (or `GET /health`).

Then set the relay URL in the app build, or in the app settings for an
existing install, so that the app registers with your relay.

### Replacing a Plimail relay

The relay reads a Plimail `relay.env` unchanged (`RELAY_PUBLIC_URL`, `PORT`,
`RELAY_DB`, `TRUST_PROXY`, `RELAY_INSTANCES`, `FCM_SERVICE_ACCOUNT_FILE`,
`APNS_TEAM_ID`, `APNS_KEY_ID`, `APNS_KEY_FILE`, `APNS_BUNDLE_ID`) and opens
the Plimail SQLite file as is, so registered phones keep working and Plimail
instances keep their `PUSH_RELAY_URL` and `PUSH_RELAY_TOKEN`. To serve
DumbMonit from the same host, add `RELAY_SEAL_KEYS` and an apps file that
lists the `dumbmonit` app.

1. Back up the SQLite file (`relay.sqlite`, plus `-wal` and `-shm` if present)
   while the old relay is stopped, or with `sqlite3 relay.sqlite ".backup ..."`.
2. Run the new container on the same data volume, as the same user as the old
   one (the Plimail image runs as `node`, uid `1000`), with
   `RELAY_LISTEN=0.0.0.0:<the old PORT>` because the image sets `RELAY_LISTEN`.
3. Stop the old relay, start the new one on the same host port, and check
   `GET /health`, then `GET /healthz` for the list of apps.

To roll back, stop the new relay and start the old one on the same volume:
the schema is unchanged, and registrations made in the meantime remain valid
for it.

## Compatibility tests

`crates/push-relay/compat/run-plimail-tests.sh` runs Plimail's push relay test
cases against this relay over HTTP. It exports a Plimail checkout (argument)
or clones one (`PLIMAIL_GIT`, `PLIMAIL_REF`), builds the relay image (or uses
a static binary from `RELAY_BIN`), copies `crates/push-relay/compat/plimail/`
into `apps/push-relay/test-rust/`, and runs them with Vitest in Plimail's Node
image, using Plimail's own fakes (`test/helpers.ts`) and `@plimail/push`.
`BASELINE=1` first runs Plimail's own suite on the TypeScript relay.

| Suite | Covers |
|---|---|
| `app.http.test.ts` | Every case of `src/app.test.ts`: registration (endpoint shape, idempotence, each `400` message, non-JSON body, rate limit), unregistration, push forwarding (`TTL`, `Urgency`, `Topic`), `404`, VAPID `401`/`403`, header errors, size limits, `410` and deletion, `502` after three tries, retry then delivery, no retry on refusal, short and long `Retry-After`, the three push rate limits, instance authentication before any lookup, and logs free of tokens and payloads. |
| `e2e.http.test.ts` | Every case of `test/e2e.test.ts`: `@plimail/push` sending through an HTTPS front to the relay, the fake FCM and fake APNs (HTTP/2) receiving what the fake device decrypts, including the largest X-Wing payload, `410` on uninstall, backoff over `503` and `429`, `401` without the instance token. |
| `providers.http.test.ts` | What reaches APNs and FCM (`src/providers/*.test.ts`): headers, priorities, expiration, collapse id, sandbox gateway, payloads, the ES256 provider token, Apple reasons mapped to `410` or `502`, the reused OAuth token. |

Not covered over HTTP, because they need Plimail's injected clock or test
internal functions: the renewal of a rate-limit window, the exact backoff
waits, the 40-minute APNs token and FCM token expiry, and Plimail's unit tests
of its own modules (`config`, `clientAddress`, `vapid`, `backoff`, `size`).
The Rust tests port these: `plimail/vapid.rs` (every `vapid.test.ts` case),
`plimail/backoff.rs`, `plimail/instances.rs`, `plimail/store.rs` (including a
file written in Plimail's format), `plimail/tests.rs` (`app.test.ts` in
process), `config.rs` (a Plimail `relay.env` starts unchanged), and the
payload tests in `apns.rs` and `fcm.rs`.

Known differences with the TypeScript relay, none visible to Plimail
instances or apps: the APNs JWT header also carries `"typ": "JWT"`; a
`Retry-After` given as an HTTP date is not read (the relay then waits as for a
missing one); a rate limit set to `0` turns the limit off instead of allowing
one call per minute; and a wrong method on a known path answers `405` instead
of `404`.
