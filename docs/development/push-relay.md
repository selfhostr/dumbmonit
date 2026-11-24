# Push relay for the mobile app

The Android app shows DumbMonit in a WebView, and a WebView has no Push API, so
a browser-style [Web Push](../notifications.md#web-push) subscription is not
possible inside the app. The push relay (`crates/push-relay`, image built from
`crates/push-relay/Dockerfile`) fills that gap. It gives the app an ordinary Web
Push endpoint and forwards every message posted to it to Firebase Cloud
Messaging (FCM), which wakes the phone.

DumbMonit servers need no change and no setting. To them, the relay is just
another push service: they encrypt the message (RFC 8291, `aes128gcm`), sign
the request (VAPID, RFC 8292) and post it to the endpoint the app registered.

This page is for whoever runs the relay. The official one is
`https://push.dumbmonit.selfhostr.io`. Running your own makes sense only when
you also build the app with your own Firebase project.

## How it works

1. The app gets an FCM token from Firebase. It sends that token and the
   server's VAPID public key to `POST /v1/register`.
2. The relay seals both values with AES-256-GCM and returns
   `https://<relay>/v1/p/<sealed>`. The app generates its own P-256 key pair
   and auth secret, then subscribes to the DumbMonit server with that endpoint,
   exactly as a browser would.
3. When an alert fires, the server posts the encrypted message to the
   endpoint. The relay opens the seal, checks that the VAPID signature was made
   with the key sealed at registration, and sends the encrypted bytes to FCM
   as a data message (`b` = the body in base64, `u` = the urgency).
4. The app decrypts the message with its private key and shows the
   notification.

The relay never holds a key that can read a notification. Only the phone can
decrypt them.

## Privacy

- **No database.** Everything the relay needs travels inside the sealed
  endpoint. Rate-limit counters live in memory and reset on restart.
- **No content logging.** Logs never contain message bodies, FCM tokens,
  sealed endpoints or request paths. They contain only status codes and error
  classes, such as "FCM refused the message, status 404".
- **End-to-end encryption.** The relay and Google see an opaque blob, the
  size of the message, its urgency and its TTL. They do not see the title,
  the device or the alert.
- **One sender per subscription.** A push is accepted only when it is signed
  by the VAPID key sealed at registration, so a leaked endpoint cannot be used
  to spam the phone.

## API

| Route | Purpose |
|---|---|
| `POST /v1/register` | Body `{"token": "<FCM token>", "vapid": "<server VAPID public key, base64url>"}`. Answers `200 {"endpoint": "https://<relay>/v1/p/<sealed>"}`. `400` for an invalid token or key, `429` above the per-IP rate. |
| `POST /v1/p/{sealed}` | A standard Web Push request (RFC 8030): `Content-Encoding: aes128gcm`, `TTL`, optional `Urgency`, `Authorization: vapid t=<JWT>, k=<key>`. Answers `201` once FCM accepts the message. |
| `GET /healthz` | `200 {"status": "ok", "fcm": true}`. `fcm` is `false` when no service account is configured. |

Answers from the push route:

| Status | Meaning | What the DumbMonit server does |
|---|---|---|
| `201` | Delivered to FCM | Records the success |
| `400` | Missing `TTL`, bad `Urgency`, empty body, or FCM refused the message for a reason other than the token | Records the error |
| `401` | Missing or invalid VAPID signature, wrong audience, token expired or valid for more than 24 h | Records the error |
| `403` | The VAPID key is not the one sealed in this endpoint | Records the error |
| `404` | Unknown endpoint (altered, or sealed with a retired key) | Deletes the subscription |
| `410` | FCM says the token is dead (`UNREGISTERED`, or an invalid token) | Deletes the subscription |
| `413` | Body over 4096 bytes, or too large for FCM once base64-encoded (about 3 KB of body) | Records the error |
| `415` | `Content-Encoding` is not `aes128gcm` | Records the error |
| `429` | Rate limit reached (`Retry-After` set) | Records the error |
| `502` | FCM quota or outage, or the relay cannot authenticate (`Retry-After` set) | Records the error |
| `503` | FCM is not configured on this relay | Records the error |

The VAPID token's `aud` claim must equal the origin of `RELAY_PUBLIC_URL`, and
`exp` must be in the future and no more than 24 hours ahead (with one minute
of clock tolerance). DumbMonit servers sign for 12 hours.

## Configuration

| Variable | Default | Meaning |
|---|---|---|
| `RELAY_PUBLIC_URL` | required | Public URL of the relay, for example `https://push.example.org`. Endpoints are built from it, and its origin is the VAPID audience. |
| `RELAY_SEAL_KEYS` | required | Sealing keys, `kid:base64key` separated by commas, **newest first**. Each key is 32 random bytes. Key ids use `A-Z a-z 0-9 . _ -`, at most 16 characters. |
| `FCM_SERVICE_ACCOUNT_FILE` | unset | Path to the Firebase service account JSON. When unset, registration works and pushes answer `503`. When set but unreadable, the relay refuses to start. |
| `RELAY_LISTEN` | `0.0.0.0:8080` | Listen address. |
| `RELAY_CLIENT_IP_HEADER` | unset | Header set by your reverse proxy with the client address, for example `X-Forwarded-For` or `CF-Connecting-IP`. The relay uses the last value. Set it only behind a proxy that overwrites this header. |
| `RELAY_RATE_REGISTER_PER_IP` | `20` | Registrations per minute per client IP. IPv6 addresses count per /64. |
| `RELAY_RATE_PUSH_PER_IP` | `600` | Pushes per minute per sending server IP. |
| `RELAY_RATE_PUSH_PER_ENDPOINT` | `60` | Pushes per minute per endpoint, that is per phone and server. |
| `RUST_LOG` | `info,hyper=warn` | Log filter. |

A rate set to `0` turns that limit off.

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
   point `FCM_SERVICE_ACCOUNT_FILE` at it.

The relay signs an OAuth2 assertion with that key, exchanges it at Google's
token endpoint for an access token, and reuses the token until shortly before
it expires.

## Deploy

```sh
docker build -f crates/push-relay/Dockerfile -t dumbmonit-push-relay .
```

The image is `scratch` plus the static binary and the Mozilla CA bundle. It
runs as `65532:65532` and needs no writable path. A minimal Compose service:

```yaml
services:
  push-relay:
    image: dumbmonit-push-relay
    restart: unless-stopped
    read_only: true
    environment:
      RELAY_PUBLIC_URL: https://push.example.org
      RELAY_SEAL_KEYS: ${RELAY_SEAL_KEYS}
      FCM_SERVICE_ACCOUNT_FILE: /run/secrets/fcm.json
      RELAY_CLIENT_IP_HEADER: X-Forwarded-For
    secrets:
      - source: fcm
        target: fcm.json
    ports:
      - "127.0.0.1:8080:8080"

secrets:
  fcm:
    file: ./fcm-service-account.json
```

Put a TLS-terminating reverse proxy in front of it. DumbMonit servers only
post to public `https://` endpoints. The image has no shell or `curl`, so
check health from outside with `GET /healthz`.

Then set the relay URL in the app build, or in the app settings for an
existing install, so that the app registers with your relay.
