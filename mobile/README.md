# DumbMonit mobile app

Expo (SDK 58) + expo-router + TypeScript strict. Bundle id / package `io.selfhostr.dumbmonit`, URL scheme `dumbmonit`.
iOS first; Android builds from the same code.

It reuses the web interface's API types and calls (`web/src/lib/api`) through a Metro resolver
(see `metro.config.js`): `#lib/...` points at `web/src/lib`, `./x.js` resolves to `x.ts`, the web
`api/client.ts` is replaced by `src/api/client.ts` (certificate-pinned transport + device key, never cookies),
and `#lib/paraglide/messages.js` is replaced by `src/i18n/messages.ts`.

The native module (`modules/dm-native`: pinned TLS fetch, secure storage, push) and its config plugin
(`plugins/with-dm-native.js`) are written separately; this app imports them as `dm-native`.

## Run on the Mac (iOS)

```bash
cd mobile
npm i                      # also run `npx expo install --fix` if Expo reports version drift
npm run messages           # builds src/i18n/generated (runs by itself before start/prebuild/test)
npx expo prebuild -p ios   # generates ios/ (the dm-native plugin adds the push entitlement and App Group)
open ios/DumbMonit.xcworkspace
```

In Xcode: select the `DumbMonit` target, Signing & Capabilities, pick your team, keep the bundle id
`io.selfhostr.dumbmonit` (or change it in `app.config.ts`). Check that the **App Group** and **Push
Notifications** capabilities are present on the app and on the notification extension (added by the
plugin; they must be enabled for your team in the Apple developer portal). Run on a device: the camera,
push and biometrics do not work in the simulator.

Android: `npx expo prebuild -p android`, then `npx expo run:android`.

Tests: `npm test` (vitest, plain TypeScript, no device). Types: `npm run typecheck`.

## Pairing

On the server: Settings, Mobile app, shows a QR code with `dumbmonit://pair?u=<base url>&c=<code>&p=<sha256 pin>`.
The app scans it (or opens it as a deep link, or takes it pasted), then `POST /api/auth/mobile/complete`
with `{code, device_name, mode: "token"}` and keeps the returned `dmd_...` key in the Keychain/Keystore.
Every call sends `Authorization: Bearer dmd_...` and `X-Requested-With: DumbMonit`. A 401 forgets that server.
A 403 (browser-only route, step-up) never forgets it: a device key can never confirm a sensitive action.
`http://` servers are allowed with an "unencrypted" mention. Pairing again with the same server or address replaces it.
The QR pin `p` is `sha256//<base64 SPKI digest>`; empty means a trusted certificate (system trust store) or `http://`.

Servers are keyed by the `server_id` of the pairing response. Besides the JSON list, the app mirrors
`server:<id>:url`, `server:<id>:token`, `server:<id>:pin` and `servers:active` into the secure storage for the
native side (Notification Service Extension, notification actions while the app is closed).

Notification payload contract (decrypted natively): `alert_id`, `target_id`, `server_id`, `title`, `body`, `url`, `tag`.
A tap opens the alert on the server named by `server_id`; Acknowledge calls `POST /api/alerts/{fp}/ack`, Mute 1 h
`POST /api/alerts/silences` (one hour on `target_id`). Widget links `dumbmonit://alerts/<fp>` are rewritten by
`app/+native-intent.tsx`.

Push: `src/api/push.ts` `registerDevicePush()` registers the device token on
`https://push.dumbmonit.selfhostr.io/v1/register` with the server's VAPID key and registers the sealed endpoint
it returns through `POST /api/auth/mobile/push` (`{platform, relay_endpoint, p256dh, auth}`). Signing out
deletes it; Android needs `google-services.json` (or `GOOGLE_SERVICES_JSON`), never committed.

## Features

Several servers (switcher in the header and in Settings), Overview, Alerts (filter, acknowledge, mute with
duration and reason), Monitors (search, filter, 1 h / 24 h / 7 d chart), Settings (notifications, optional
biometric lock on launch and after 5 minutes away, open in browser, log out), offline cache with a "last
updated" banner, two-pane layout from 768 pt, and 17 languages: web keys come from `web/messages`; the
app's own keys (`mobile_*`) are in `src/i18n/mobile/<locale>.json` for all 17 locales (English is the fallback
for a missing key). `scripts/extract-messages.mjs` keeps only the keys used.

### Management (Settings, Manage)

Under `app/(manage)/manage/` (logic and screens in `src/manage/`): Monitors (create, edit, test, pause, delete;
the form is built from `GET /api/collectors`), Alert rules, Notification channels (`GET /api/notify/kinds`,
test, delete), Maintenance windows (schedule, end), Status pages (basic fields, open the public page), Wall
(full screen, landscape, kept awake), Reports (send now, retry, open the PDF), Topology (read-only, drag and
pinch), Backups (run, share a file). Accounts and API tokens stay in the browser (the device key cannot manage
them): the hub shows "open in browser" rows.

- Forms never read a secret back: the server sends `has_secret`; a blank secret field is left out of the
  payload (the saved value is kept), clearing is a separate switch (`credential: none` for monitors,
  `secrets: {}` for channels). A field or option type this build does not know is edited as text.
- Files (report PDF, backups) are downloaded with `expo-file-system` and the device key, then handed to the
  share sheet (`expo-sharing`). That download uses the system trust store: a server paired with a pinned
  self-signed certificate cannot serve files this way, and the app says to open it in the browser.
- The topology view uses `react-native-svg` with the built-in `PanResponder` (drag, pinch, zoom buttons).

## Extending (management screens)

Add new screens under `app/(manage)/` (expo-router picks them up; link to them from a screen or a
Settings row) without editing the existing files. Building blocks:

- **API**: `import { ... } from '../../src/api'` (`src/api/index.ts`). It is the web API modules running on the
  mobile client: `listTargets`, `createTarget`... To expose another web call add
  `export { ... } from '#lib/api/<module>.js'` to that file. Types come from the same import (`Target`, `Silence`...).
  Errors are `ApiError` (`message`, `hint`, `status`, `code`); `toApiError(cause)` normalises anything thrown.
  Never call `fetch` for the server: use `request()` or a web API function.
- **Data hook**: `useLive(key, fetcher, { intervalMs })` (`src/hooks/useLive.ts`) gives
  `{ data, error, loading, refreshing, staleSince, refresh }`, caches per server for offline use and refreshes
  every 30 s while the app is open. Mutations: call the API function, then `refresh()`.
- **UI**: `import { ... } from '../../src/ui'`: `Screen`, `Card`, `AppText`, `Button`, `Chip`, `Field`,
  `Banner`, `StaleBanner`, `ErrorState`, `EmptyState`, `Loading` (primitives); `ListRow`, `ItemList`,
  `MasterDetail` (list/detail, two panes from 768 pt), `Sheet` (bottom sheet); `FormField`, `TextField`,
  `SwitchRow`, `Segmented` (forms); `StatusGlyph`, `StatusBadge` (status is shape + word, never colour alone);
  `Sparkline`, `LineChart`. Tokens and `useTheme()` are in `src/theme.ts` (tap target `TAP` = 44 pt).
- **Strings**: use `m.mobile_<zone>_<meaning>()` (or an existing web key) and add the key to
  `src/i18n/mobile/en.json` plus the other locale files; `npm run messages` fails on a missing English key.
- **Servers**: `useServers()` (`src/session/hooks.ts`) for the active server; `src/session/servers.ts` for add/remove.
