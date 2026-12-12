/**
 * Acknowledge / Mute 1 h pressed on a notification while the app listens
 * (`addNotificationActionListener`). Same calls as the native fallback
 * (dm-native `AlertActionPerformer` / `AlertActions`), sent to the server
 * named by the payload's `server_id`:
 *  - ack: `POST /api/alerts/{fingerprint}/ack` (server default duration);
 *  - mute: `POST /api/alerts/silences`, a one-hour window on the alert's
 *    monitor (`target_id`); without one, an acknowledgement for one hour.
 */
import type { NotificationActionData } from 'dm-native';
import { ApiError, requestOn } from './client';
import { m } from '../i18n/messages';
import { getActive, getState } from '../session/servers';

export const MUTE_SECS = 3600;

export function muteWindow(targetId: number, now = new Date()) {
  return {
    name: 'Muted from the mobile app',
    target_id: targetId,
    schedule: {
      kind: 'once' as const,
      starts_at: now.toISOString(),
      ends_at: new Date(now.getTime() + MUTE_SECS * 1000).toISOString()
    }
  };
}

export async function performNotificationAction(data: NotificationActionData): Promise<void> {
  const server = data.serverId ? getState().servers.find((s) => s.id === data.serverId) : getActive();
  // An alert of a server this phone no longer follows: nothing to call.
  if (!server) throw new ApiError(m.api_hint_unauthorized(), 401);
  const endpoint = { baseUrl: server.baseUrl, pin: server.pin, token: server.token };
  const ack = `/alerts/${encodeURIComponent(data.alertId)}/ack`;
  if (data.action === 'ack') {
    await requestOn(endpoint, ack, { method: 'POST', body: {} });
    return;
  }
  const target = data.targetId === undefined ? NaN : Number(data.targetId);
  if (Number.isInteger(target)) {
    await requestOn(endpoint, '/alerts/silences', { method: 'POST', body: muteWindow(target) });
  } else {
    await requestOn(endpoint, ack, { method: 'POST', body: { duration_secs: MUTE_SECS } });
  }
}
