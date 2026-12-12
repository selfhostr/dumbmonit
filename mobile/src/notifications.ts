import { parseOpenAlertLink } from './link';

/** What a notification tap carries (dm-native `NotificationOpenData`). */
export interface OpenPayload {
  /** Alert fingerprint (`alert_id` of the push payload). */
  alertId?: string;
  /** `server_id` of the server that sent the push. */
  serverId?: string;
  /** The payload `url`: relative for server pushes, or `dumbmonit://alert/<fingerprint>?u=<base url>`. */
  url?: string;
}

export interface OpenTarget {
  /** The paired server to switch to, or null to stay on the active one. */
  serverId: string | null;
  fingerprint: string;
}

/**
 * Where a notification tap goes: the alert `alertId` on the server whose id is
 * `serverId` (paired servers are keyed by their `server_id`). A `dumbmonit://alert/…`
 * link in `url` also works, its `u` parameter picking the server by address.
 * A push from a server this phone no longer follows opens nothing.
 */
export function resolveOpen(payload: OpenPayload, servers: { id: string; baseUrl: string }[]): OpenTarget | null {
  const link = payload.url ? parseOpenAlertLink(payload.url) : null;
  const fingerprint = payload.alertId ?? link?.fingerprint;
  if (!fingerprint) return null;
  if (payload.serverId) {
    const server = servers.find((s) => s.id === payload.serverId);
    return server ? { serverId: server.id, fingerprint } : null;
  }
  const server = link?.baseUrl ? servers.find((s) => s.baseUrl === link.baseUrl) : undefined;
  return { serverId: server?.id ?? null, fingerprint };
}
