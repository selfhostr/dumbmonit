# dumbmonit-browser

Playwright sidecar used by DumbMonit `browser` monitors. It runs a scenario (a list of steps) in a
fresh Chromium context and reports the result. It is only reachable by the DumbMonit server.

User documentation: `docs/monitors/browser.md`.

## Environment

| Variable | Default | Meaning |
|---|---|---|
| `BROWSER_TOKEN` | required, 32 characters or more | bearer token the server must send |
| `BROWSER_CONCURRENCY` | `2` | simultaneous runs (1 to 16), the next one gets `429`; a `"priority": "manual"` run is admitted only while at least one slot stays free for scheduled runs (`429` otherwise; with a concurrency of 1 only when idle) |
| `BROWSER_PORT` | `3000` | listening port |
| `BROWSER_SANDBOX` | `auto` | `auto` tries the Chromium sandbox and falls back without it, `1` requires it (startup fails otherwise), `0` disables it. `GET /v1/health` reports `sandbox` |
| `BROWSER_SHUTDOWN_GRACE_MS` | `30000` | time given to running scenarios after SIGTERM |

## API (v1)

- `GET /v1/health` without authentication.
- `POST /v1/run` with `Authorization: Bearer <token>`, JSON body up to 256 KiB. Optional
  `"priority": "scheduled"` (default) or `"manual"`.

Statuses: `200` run done (success or not, see `ok`), `400` invalid request, `401` bad token,
`413` body too large, `429` at capacity, `503` shutting down. The result is sent as soon as the
scenario ends; the browser context is closed afterwards, and the slot is held until then.

## Network filter

Each run starts a local HTTP/CONNECT forward proxy on `127.0.0.1` (`src/proxy.mjs`) and forces its
browser context to use it for every connection, loopback included (`<-loopback>`). The proxy
resolves the target host itself, checks every resolved address against `deny_cidrs` (unless
`allow_private` or `allow_hosts`), refuses hosts that do not resolve, and connects to the checked
address, never to a second resolution. Redirects, subresources, `fetch`, WebSockets and workers
all go through it. The shared browser is launched with a proxy that refuses everything, so nothing
leaves without the filter of a run. A request route keeps refusing non-HTTP schemes and reports
blocked URLs early. Reported URLs carry no query string, fragment or credentials.

## Develop

```sh
npm ci
npx playwright install chromium   # only for the end to end test
npm test
```

The end to end test is skipped when the Chromium binary is not installed.
