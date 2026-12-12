/**
 * Push notifications of the phone.
 *
 * Flow (relay contract, crates/push-relay `POST /v1/register`):
 *  1. native `registerPush()` gives the APNs / FCM device token and the p256dh + auth secrets;
 *  2. the relay turns {token, vapid, platform} into a sealed Web Push endpoint
 *     (`https://push.dumbmonit.selfhostr.io/v1/p/<sealed>`); `vapid` is the server's own public key;
 *  3. that endpoint is registered on the server like a browser subscription
 *     (`POST /api/webpush/subscriptions`, same route as the web interface).
 */
import { registerPush, secureDelete, secureGet, secureSet, unregisterPush } from 'dm-native';
import { deletePushDevice, getPushOverview, savePushSubscription, sendPushTest } from '#lib/api/webpush.js';
import type { PushDevice, PushTestReport } from '#lib/api/types.js';
import { ApiError } from './client';
import { m } from '../i18n/messages';
import { getActive } from '../session/servers';

export const PUSH_RELAY_URL = 'https://push.dumbmonit.selfhostr.io';

const deviceKey = (serverId: string) => `dm.push.device.${serverId}`;

export async function pushDeviceId(serverId: string): Promise<number | null> {
  const raw = await secureGet(deviceKey(serverId));
  const id = raw ? Number(raw) : NaN;
  return Number.isFinite(id) ? id : null;
}

/**
 * REGISTER THIS PHONE FOR PUSH ON THE ACTIVE SERVER.
 * The only place that knows the relay; everything else calls this function.
 */
export async function registerDevicePush(): Promise<PushDevice> {
  const server = getActive();
  if (!server) throw new ApiError(m.api_hint_unauthorized(), 401);
  const overview = await getPushOverview();
  const device = await registerPush();
  let endpoint: string | undefined;
  try {
    const response = await fetch(`${PUSH_RELAY_URL}/v1/register`, {
      method: 'POST',
      credentials: 'omit',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ token: device.deviceToken, vapid: overview.public_key, platform: device.platform })
    });
    if (!response.ok) throw new ApiError(m.mobile_push_relay_refused(), response.status);
    endpoint = ((await response.json()) as { endpoint?: string }).endpoint;
  } catch (cause) {
    if (cause instanceof ApiError) throw cause;
    throw new ApiError(m.mobile_push_relay_unreachable(), 0);
  }
  if (!endpoint) throw new ApiError(m.mobile_push_relay_refused(), 502);
  const saved = await savePushSubscription({ endpoint, keys: { p256dh: device.p256dh, auth: device.auth } });
  await secureSet(deviceKey(server.id), String(saved.id));
  return saved;
}

/** Stops push for this phone: server side row, then the native registration. */
export async function unregisterDevicePush(): Promise<void> {
  const server = getActive();
  if (server) {
    const id = await pushDeviceId(server.id);
    if (id !== null) {
      try {
        await deletePushDevice(id);
      } catch {
        /* the server may already have dropped it */
      }
      await secureDelete(deviceKey(server.id));
    }
  }
  await unregisterPush();
}

export function sendTestPush(): Promise<PushTestReport> {
  return sendPushTest();
}
