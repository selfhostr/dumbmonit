/**
 * Native push notifications of the phone, per paired server.
 *
 * Flow:
 *  1. native `registerPush()` gives the APNs / FCM device token and this
 *     phone's Web Push keys (p256dh + auth, the same for every server);
 *  2. the relay (crates/push-relay, `POST /v1/register`) turns
 *     {token, vapid, platform} into a sealed Web Push endpoint
 *     (`https://push.selfhostr.io/v1/p/<sealed>`); `vapid` is the
 *     server's own VAPID public key, so each server gets its own endpoint;
 *  3. that endpoint is registered on the server for this app session
 *     (`POST /api/auth/mobile/push`, `api::mobile::NativePushPayload`); it
 *     leaves with the session (sign-out, revocation).
 */
import Constants from 'expo-constants';
import { registerPush } from 'dm-native';
import { getPushOverview, sendPushTest } from '#lib/api/webpush.js';
import type { PushDevice, PushTestReport } from '#lib/api/types.js';
import { ApiError, request } from './client';
import { m } from '../i18n/messages';
import { getActive } from '../session/servers';

export const PUSH_RELAY_URL: string =
  (Constants.expoConfig?.extra?.pushRelayUrl as string | undefined) ?? 'https://push.selfhostr.io';

const MOBILE_PUSH = '/auth/mobile/push';

/** Asks the relay for this phone's sealed endpoint for one server (its VAPID key). */
async function relayEndpoint(token: string, vapid: string, platform: 'ios' | 'android'): Promise<string> {
  let endpoint: string | undefined;
  try {
    const response = await fetch(`${PUSH_RELAY_URL}/v1/register`, {
      method: 'POST',
      credentials: 'omit',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ token, vapid, platform })
    });
    if (!response.ok) throw new ApiError(m.mobile_push_relay_refused(), response.status);
    endpoint = ((await response.json()) as { endpoint?: string }).endpoint;
  } catch (cause) {
    if (cause instanceof ApiError) throw cause;
    throw new ApiError(m.mobile_push_relay_unreachable(), 0);
  }
  if (!endpoint || !endpoint.startsWith('https://')) throw new ApiError(m.mobile_push_relay_refused(), 502);
  return endpoint;
}

/** REGISTER THIS PHONE FOR PUSH ON THE ACTIVE SERVER. The only place that knows the relay. */
export async function registerDevicePush(): Promise<PushDevice> {
  if (!getActive()) throw new ApiError(m.api_hint_unauthorized(), 401);
  const overview = await getPushOverview();
  const device = await registerPush();
  const relay_endpoint = await relayEndpoint(device.deviceToken, overview.public_key, device.platform);
  return request<PushDevice>(MOBILE_PUSH, {
    method: 'POST',
    body: { platform: device.platform, relay_endpoint, p256dh: device.p256dh, auth: device.auth }
  });
}

/** True when this app session has a push registration on the active server. */
export async function hasDevicePush(): Promise<boolean> {
  try {
    await request<PushDevice>(MOBILE_PUSH, { anticipated: true });
    return true;
  } catch (cause) {
    if (cause instanceof ApiError && cause.status === 404) return false;
    throw cause;
  }
}

/**
 * Stops push from the active server for this phone. The native registration
 * stays: other paired servers may still use it (see `forgetServer`).
 */
export async function unregisterDevicePush(): Promise<void> {
  try {
    await request<void>(MOBILE_PUSH, { method: 'DELETE', anticipated: true });
  } catch (cause) {
    if (!(cause instanceof ApiError && cause.status === 404)) throw cause;
  }
}

export function sendTestPush(): Promise<PushTestReport> {
  return sendPushTest();
}
