import { requestOn } from './client';
import type { PairLink } from '../link';
import type { ServerRecord } from '../session/servers';

export interface MobileCompleteResponse {
  token: string;
  session_id: string | number;
  user: { username: string; display_name?: string; role?: string };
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
