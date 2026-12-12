// Native side of the DumbMonit app: pinned HTTPS, secure storage, push
// (APNs/FCM + Web Push decryption in the Notification Service Extension /
// FirebaseMessagingService), notification actions and the home screen widget.
import DmNative from './src/DmNativeModule';
import type {
  NotificationActionData,
  NotificationOpenData,
  PinnedRequestInit,
  PinnedResponse,
  PushRegistration,
  Subscription,
} from './src/DmNative.types';

export type {
  NotificationActionData,
  NotificationOpenData,
  PinnedFetchErrorCode,
  PinnedRequestInit,
  PinnedResponse,
  PushRegistration,
  Subscription,
  WidgetSnapshot,
} from './src/DmNative.types';

/**
 * HTTP request that only talks to the server whose certificate public key
 * matches `pinSha256` (base64 SHA-256 of the SubjectPublicKeyInfo; a
 * `sha256//` prefix is accepted). Self-signed certificates are accepted only
 * through the pin. `null` is meant for `http://` URLs. Never sends or stores
 * cookies, never follows redirects (3xx are returned as is).
 * Rejects with `error.code` = "PIN_MISMATCH" | "NETWORK" | "TIMEOUT".
 */
export function pinnedFetch(
  url: string,
  init: PinnedRequestInit,
  pinSha256: string | null,
): Promise<PinnedResponse> {
  return DmNative.pinnedFetch(url, init ?? {}, pinSha256);
}

/** Keychain (shared with the extensions through the App Group) / Keystore-sealed prefs. */
export function secureSet(key: string, value: string): Promise<void> {
  return DmNative.secureSet(key, value);
}

export function secureGet(key: string): Promise<string | null> {
  return DmNative.secureGet(key);
}

export function secureDelete(key: string): Promise<void> {
  return DmNative.secureDelete(key);
}

/**
 * Asks for the notification permission, gets the APNs/FCM token and returns
 * the Web Push keys of this device (kept across calls). Rejects with
 * "PERMISSION_DENIED" or "REGISTRATION_FAILED".
 */
export function registerPush(): Promise<PushRegistration> {
  return DmNative.registerPush();
}

/** Drops the APNs/FCM registration and the Web Push keys. */
export function unregisterPush(): Promise<void> {
  return DmNative.unregisterPush();
}

/** Tap on a notification while the app is running (or resumed). */
export function addNotificationOpenListener(cb: (data: NotificationOpenData) => void): Subscription {
  return DmNative.addListener('onNotificationOpen', cb);
}

/**
 * Acknowledge / Mute 1 h pressed on a notification. While a listener is
 * registered, JS performs the action; otherwise the native side does it with
 * the stored token: `POST {server}/api/alerts/{alertId}/ack`, or for Mute
 * `POST {server}/api/alerts/silences` (one hour on `targetId`).
 */
export function addNotificationActionListener(cb: (data: NotificationActionData) => void): Subscription {
  return DmNative.addListener('onNotificationAction', cb);
}

/** The notification tap that launched the app, returned once. */
export function getInitialNotification(): Promise<NotificationOpenData | null> {
  return DmNative.getInitialNotification();
}

/** Stores the widget data (a `WidgetSnapshot` as JSON) and reloads the widgets. */
export function updateWidgetSnapshot(json: string): Promise<void> {
  return DmNative.updateWidgetSnapshot(json);
}
