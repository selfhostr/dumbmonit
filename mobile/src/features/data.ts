/**
 * Pure helpers and loaders shared by the screens: no React, so they are unit tested.
 */
import {
  getOverviewWidgets,
  listAlerts,
  listSilences,
  listTargets,
  type Alert,
  type AlertSeverity,
  type OverviewWidgets,
  type Silence,
  type Target,
  type WidgetStatus
} from '../api';
import type { StatusKind } from '../ui/status';

/** The server stores UTC without a suffix. */
export function parseServerDate(value: string | null | undefined): Date | null {
  if (!value) return null;
  const hasZone = /(Z|[+-]\d{2}:?\d{2})$/.test(value);
  const date = new Date(hasZone ? value : `${value.replace(' ', 'T')}Z`);
  return Number.isNaN(date.getTime()) ? null : date;
}

export function formatWhen(value: string | null | undefined): string {
  const date = parseServerDate(value);
  return date ? date.toLocaleString([], { day: '2-digit', month: 'short', hour: '2-digit', minute: '2-digit' }) : '';
}

// --- Alerts -------------------------------------------------------------------

export type AlertFilter = 'active' | 'acked' | 'muted' | 'all';

const SEVERITY_RANK: Record<AlertSeverity, number> = { critical: 0, warning: 1, info: 2 };

export function severityKind(severity: AlertSeverity): StatusKind {
  return severity === 'critical' ? 'critical' : severity === 'warning' ? 'warning' : 'info';
}

export function alertTitle(alert: Alert, target: Target | undefined): string {
  const rule = alert.rule_name || alert.rule_uid;
  return target ? `${target.name} · ${rule}` : rule;
}

/** Firing, not hidden by acknowledgement, mute or a parent device: what asks for action. */
export function needsAction(alert: Alert): boolean {
  return (
    !alert.dismissed &&
    alert.effective_phase === 'firing' &&
    !alert.acked &&
    !alert.silenced &&
    !alert.suppressed &&
    alert.severity !== 'info'
  );
}

export function matchesFilter(alert: Alert, filter: AlertFilter): boolean {
  if (alert.dismissed) return false;
  switch (filter) {
    case 'active':
      return needsAction(alert);
    case 'acked':
      return alert.acked;
    case 'muted':
      return alert.silenced || alert.suppressed;
    case 'all':
      return true;
  }
}

export function sortAlerts(alerts: Alert[]): Alert[] {
  return [...alerts].sort((a, b) => {
    const bySeverity = SEVERITY_RANK[a.severity] - SEVERITY_RANK[b.severity];
    if (bySeverity !== 0) return bySeverity;
    const since = (x: Alert) => parseServerDate(x.firing_since ?? x.condition_since)?.getTime() ?? 0;
    return since(b) - since(a);
  });
}

export const ACK_DURATIONS = [
  { id: '1h', secs: 3600 },
  { id: '4h', secs: 4 * 3600 },
  { id: '1d', secs: 24 * 3600 },
  { id: 'resolved', secs: 30 * 24 * 3600 }
] as const;

export const MUTE_DURATIONS = [
  { id: '1h', secs: 3600 },
  { id: '4h', secs: 4 * 3600 },
  { id: '1d', secs: 24 * 3600 },
  { id: '7d', secs: 7 * 24 * 3600 },
  { id: 'resolved', secs: 30 * 24 * 3600 }
] as const;

/** Mute one alert (its own labels), like the web "snooze": sibling rules on the device keep talking. */
export function mutePayload(alert: Alert, target: Target | undefined, secs: number, reason: string, now = new Date()) {
  const end = new Date(now.getTime() + secs * 1000);
  const comment = reason.trim();
  return {
    name: `Mute · ${alert.rule_name || alert.rule_uid}${target ? ` · ${target.name}` : ''}`,
    ...(comment ? { comment } : {}),
    target_id: alert.target_id,
    matchers: alert.labels,
    schedule: { kind: 'once' as const, starts_at: now.toISOString(), ends_at: end.toISOString() }
  };
}

/** The active window that explains why this alert is muted, so it can be lifted. */
export function coveringSilence(alert: Alert, silences: Silence[]): Silence | null {
  return (
    silences.find(
      (s) =>
        s.active_now &&
        (s.target_id === null || s.target_id === alert.target_id) &&
        Object.entries(s.matchers).every(([key, value]) => alert.labels[key] === value)
    ) ?? null
  );
}

// --- Monitors -----------------------------------------------------------------

export interface MonitorsData {
  targets: Target[];
  statuses: Record<string, WidgetStatus>;
}

export function monitorStatus(target: Target, widget: WidgetStatus | undefined): StatusKind {
  if (!target.enabled || widget === 'paused') return 'paused';
  if (widget === 'down') return 'down';
  if (widget === 'degraded') return 'degraded';
  if (widget === 'up') return 'up';
  if (target.error_kind === 'down') return 'down';
  if (target.error_kind === 'config') return 'degraded';
  return target.last_probe_at ? 'up' : 'unknown';
}

export function statusesOf(widgets: OverviewWidgets | null): Record<string, WidgetStatus> {
  const out: Record<string, WidgetStatus> = {};
  for (const site of widgets?.sites ?? []) for (const monitor of site.monitors) out[String(monitor.id)] = monitor.status;
  return out;
}

export function filterMonitors(items: { target: Target; status: StatusKind }[], query: string, status: StatusKind | 'all') {
  const needle = query.trim().toLowerCase();
  return items.filter(
    (item) =>
      (status === 'all' || item.status === status) &&
      (!needle || `${item.target.name} ${item.target.address} ${item.target.kind}`.toLowerCase().includes(needle))
  );
}

// --- Loaders (what the screens cache) ------------------------------------------------

export async function loadWidgets(signal?: AbortSignal): Promise<OverviewWidgets | null> {
  try {
    return await getOverviewWidgets('24h', signal);
  } catch (cause) {
    if (signal?.aborted) throw cause;
    return null;
  }
}

export interface OverviewData {
  alerts: Alert[];
  targets: Target[];
  widgets: OverviewWidgets | null;
}

export async function loadOverview(signal?: AbortSignal): Promise<OverviewData> {
  const [alerts, targets, widgets] = await Promise.all([listAlerts(signal), listTargets(signal), loadWidgets(signal)]);
  return { alerts, targets, widgets };
}

export async function loadMonitors(signal?: AbortSignal): Promise<MonitorsData> {
  const [targets, widgets] = await Promise.all([listTargets(signal), loadWidgets(signal)]);
  return { targets, statuses: statusesOf(widgets) };
}

export interface AlertsData {
  alerts: Alert[];
  targets: Target[];
  silences: Silence[];
}

export async function loadAlerts(signal?: AbortSignal): Promise<AlertsData> {
  const [alerts, targets, silences] = await Promise.all([listAlerts(signal), listTargets(signal), listSilences(signal)]);
  return { alerts, targets, silences };
}
