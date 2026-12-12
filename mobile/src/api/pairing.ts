import { unregisterPush } from 'dm-native';
import { requestOn } from './client';
import { CACHE_KEYS, clearCache } from '../cache';
import type { PairLink } from '../link';
import { getState, removeServer, type ServerRecord } from '../session/servers';

/** `POST /api/auth/mobile/complete` in token mode (`api::mobile::DeviceKeyView`). */
export interface MobileCompleteResponse {
  /** `dmd_<session id>.<secret>`: shown once, kept in the secure storage only. */
  token: string;
  session_id: string;
  /** Stable id of the server, the same as in its push payloads. */
  server_id: string;
  /** Days without use after which the key expires; every use restarts them. */
  idle_days: number;
  user: { username: string; display_name?: string | null; role?: string };
}

/** Exchanges the one-time pairing code for a device key (`mode: "token"`: no cookie). */
export function completePairing(link: PairLink, deviceName: string): Promise<MobileCompleteResponse> {
  return requestOn<MobileCompleteResponse>(
    { baseUrl: link.baseUrl, pin: link.pin, token: null },
    '/auth/mobile/complete',
    { method: 'POST', body: { code: link.code, device_name: deviceName, mode: 'token' }, allowUnauthorized: true }
  );
}

/** Revokes this phone's key on the server. A failure is not fatal: the key is forgotten locally anyway. */
export function revokeSession(server: ServerRecord): Promise<void> {
  return requestOn<void>({ baseUrl: server.baseUrl, pin: server.pin, token: server.token }, '/auth/mobile/session', {
    method: 'DELETE',
    allowUnauthorized: true
  });
}

/**
 * Forgets a server on this phone: with `revoke`, first stops its native push
 * and revokes the key on the server (best effort: unreachable or already
 * revoked is fine); then drops the cache, the record and its native keys.
 * With no server left, the phone's own push registration goes too.
 */
export async function forgetServer(server: ServerRecord, revoke: boolean): Promise<void> {
  if (revoke) {
    const endpoint = { baseUrl: server.baseUrl, pin: server.pin, token: server.token };
    try {
      await requestOn<void>(endpoint, '/auth/mobile/push', { method: 'DELETE', allowUnauthorized: true });
    } catch {
      /* no registration, or unreachable: the revocation below drops it too */
    }
    try {
      await revokeSession(server);
    } catch {
      /* unreachable or already revoked: forget it here anyway */
    }
  }
  await clearCache(server.id, CACHE_KEYS);
  await removeServer(server.id);
  if (getState().servers.length === 0) {
    try {
      await unregisterPush();
    } catch {
      /* nothing registered */
    }
  }
}
