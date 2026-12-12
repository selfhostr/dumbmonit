import { parseOpenAlertLink } from './link';

export interface OpenPayload {
  alertId?: string;
  url?: string;
}

export interface OpenTarget {
  /** The paired server to switch to, or null to stay on the active one. */
  serverId: string | null;
  fingerprint: string;
}

/**
 * Where a notification tap goes. The payload carries `alertId` (the alert
 * fingerprint) and/or `url` (`dumbmonit://alert/<fingerprint>?u=<server base url>`);
 * the `u` parameter picks the right server when several are paired.
 */
export function resolveOpen(payload: OpenPayload, servers: { id: string; baseUrl: string }[]): OpenTarget | null {
  const link = payload.url ? parseOpenAlertLink(payload.url) : null;
  const fingerprint = link?.fingerprint ?? payload.alertId;
  if (!fingerprint) return null;
  const server = link?.baseUrl ? servers.find((s) => s.baseUrl === link.baseUrl) : undefined;
  return { serverId: server?.id ?? null, fingerprint };
}
