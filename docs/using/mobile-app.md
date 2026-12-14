# Mobile app

The DumbMonit app for iPhone and Android shows your overview, alerts and monitors, lets you
acknowledge or mute an alert from the lock screen, and can manage monitors, rules and channels. It
talks to your own server: there is no DumbMonit account and no cloud in between, apart from the
push relay described [below](#notifications).

## Install

- **iPhone**: through TestFlight, and later the App Store.
- **Android**: download the APK from the release page and install it (allow installing from that
  source when Android asks). It is not on the Play Store.

## Pair with a server

1. On the server, open **Settings, Mobile app**. A QR code appears.
2. In the app, tap **Add a server** and scan it. You can also open the link on the phone, or paste it.
3. Give the device a name. The app is paired.

The code is valid for **two minutes** and works once; generate a new one if it expired. The QR code also
carries the **certificate pin** of the server: the app then only talks to a server presenting that
exact certificate, which makes a self-signed certificate safe to use. With a certificate from a public
authority there is no pin and the system trust store is used.

The phone talks to the server's **public port**, 8444, which serves the app and the public
[status pages](status-pages.md) and nothing administrative. To use the app away from home, put 8444
behind your reverse proxy or forward it, and set `DUMBMONIT_PUBLIC_LISTEN_URL` to the address the
phone reaches (for example `https://monit.example.com`): the QR code then carries that address.
Without it, the QR code carries the address your browser uses, and **Settings, Mobile app** says so.
See [Public port](../reference/configuration.md#public-port).

A server reached over plain `http://` can be paired (handy on a home network), but the app marks it
**unencrypted**: anyone on the network can read the traffic and the key. Prefer https.

## The device key

Pairing gives the phone its own **device key**, kept in the iOS Keychain or the Android Keystore. It
acts as your account, with two limits:

- it cannot manage **accounts or API tokens**; the app offers an "open in browser" row instead;
- it can never confirm a **step-up action** (the actions that ask for your password or a passkey again).

The key appears in your account's **sessions** under the device name. Revoke it there and the phone
is signed out at once, with its notifications. Signing out in the app revokes it too.

## Notifications

The app receives alerts as native push notifications. A phone cannot take a browser-style
[Web Push](push-notifications.md) subscription directly, so the app registers through the
**push relay**:

- the relay gets the phone's FCM (Android) or APNs (iOS) token, the platform and your server's public
  key, and nothing else about you;
- your server encrypts every message end to end; the relay and Google or Apple only see an opaque blob,
  its size and urgency, never the title, the device or the alert;
- only the phone can decrypt it.

The official relay is `https://push.selfhostr.io`. You can run your own, for which you
need to build the app with your own Firebase and Apple credentials: see the
[push relay](../development/push-relay.md).

On a notification you can **Acknowledge** the alert or **Mute it for one hour**, without opening the
app. Tapping it opens the alert on the right server.

## Several servers

Pair as many servers as you like; the header and Settings have a switcher. Each server has its own
key and notifications. Pairing the same server again replaces the old entry.

## Lock, offline and widgets

- **Face ID or fingerprint lock** (Settings): the app asks for it on launch and after five minutes away.
- **Offline**: the last data seen is cached per server and shown with a "last updated" banner while
  the server is unreachable.
- **Widgets**: a home-screen widget shows the current problems and opens the alert when tapped.

## Limits

- File downloads (report PDFs, backups) use the system trust store. A server paired with a pinned
  self-signed certificate cannot serve files this way; open them in the browser instead.
- Accounts, API tokens and step-up actions stay in the browser.
- Push needs the relay to be reachable from your server, and Android push needs a build with Firebase configured.
