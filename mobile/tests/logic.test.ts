import { describe, expect, it } from 'vitest';
import { format, pickLocale } from '../src/i18n/format';
import { resolveOpen } from '../src/notifications';
import { lockDue } from '../src/lock-rules';
import { coveringSilence, matchesFilter, monitorStatus, mutePayload, needsAction, parseServerDate, sortAlerts } from '../src/features/data';

const alert = (over: Record<string, unknown> = {}) =>
  ({
    fingerprint: 'f',
    rule_uid: 'r',
    rule_name: 'CPU',
    severity: 'critical',
    target_id: 1,
    labels: { a: 'b' },
    phase: 'firing',
    effective_phase: 'firing',
    suppressed: false,
    silenced: false,
    acked: false,
    dismissed: false,
    firing_since: '2026-12-01 10:00:00',
    condition_since: null,
    ...over
  }) as never;

describe('alerts', () => {
  it('needsAction excludes acked, muted, suppressed, info and dismissed', () => {
    expect(needsAction(alert())).toBe(true);
    expect(needsAction(alert({ acked: true }))).toBe(false);
    expect(needsAction(alert({ silenced: true }))).toBe(false);
    expect(needsAction(alert({ suppressed: true }))).toBe(false);
    expect(needsAction(alert({ severity: 'info' }))).toBe(false);
    expect(needsAction(alert({ dismissed: true }))).toBe(false);
  });
  it('filters and sorts', () => {
    expect(matchesFilter(alert({ acked: true }), 'acked')).toBe(true);
    expect(matchesFilter(alert({ silenced: true }), 'muted')).toBe(true);
    const sorted = sortAlerts([alert({ fingerprint: 'w', severity: 'warning' }), alert({ fingerprint: 'c' })]);
    expect(sorted.map((a) => a.fingerprint)).toEqual(['c', 'w']);
  });
  it('mutePayload carries the alert labels and the reason', () => {
    const now = new Date('2026-12-01T10:00:00Z');
    const payload = mutePayload(alert(), undefined, 3600, ' planned ', now);
    expect(payload.matchers).toEqual({ a: 'b' });
    expect(payload.comment).toBe('planned');
    expect(payload.schedule).toEqual({ kind: 'once', starts_at: now.toISOString(), ends_at: '2026-12-01T11:00:00.000Z' });
  });
  it('coveringSilence finds the active matching window', () => {
    const silence = { id: 3, active_now: true, target_id: null, matchers: { a: 'b' } } as never;
    expect(coveringSilence(alert(), [silence])).toBe(silence);
    expect(coveringSilence(alert({ labels: { a: 'x' } }), [silence])).toBeNull();
  });
  it('parseServerDate reads UTC without suffix', () => {
    expect(parseServerDate('2026-12-01 10:00:00')?.toISOString()).toBe('2026-12-01T10:00:00.000Z');
    expect(parseServerDate(null)).toBeNull();
  });
});

describe('monitors', () => {
  const target = (over: Record<string, unknown> = {}) => ({ enabled: true, error_kind: null, last_probe_at: 'x', ...over }) as never;
  it('derives a status', () => {
    expect(monitorStatus(target({ enabled: false }), 'up')).toBe('paused');
    expect(monitorStatus(target(), 'down')).toBe('down');
    expect(monitorStatus(target({ error_kind: 'down' }), undefined)).toBe('down');
    expect(monitorStatus(target({ last_probe_at: null }), undefined)).toBe('unknown');
  });
});

describe('i18n format', () => {
  it('fills variables and picks plural forms', () => {
    expect(format('Hi {name}', { name: 'A' }, 'en')).toBe('Hi A');
    const plural = [
      {
        declarations: ['input count', 'local countPlural = count: plural'],
        selectors: ['countPlural'],
        match: { 'countPlural=one': '{count} item', 'countPlural=other': '{count} items' }
      }
    ];
    expect(format(plural, { count: 1 }, 'en')).toBe('1 item');
    expect(format(plural, { count: 3 }, 'en')).toBe('3 items');
  });
  it('picks the closest locale', () => {
    const all = ['en', 'fr', 'pt', 'pt-BR', 'zh-Hans', 'zh-Hant'];
    expect(pickLocale('fr-CA', all)).toBe('fr');
    expect(pickLocale('pt-BR', all)).toBe('pt-BR');
    expect(pickLocale('pt-PT', all)).toBe('pt');
    expect(pickLocale('zh-TW', all)).toBe('zh-Hant');
    expect(pickLocale('zh-CN', all)).toBe('zh-Hans');
    expect(pickLocale('sv-SE', all)).toBe('en');
  });
});

describe('notifications and lock', () => {
  const servers = [
    { id: 's1', baseUrl: 'https://one' },
    { id: 's2', baseUrl: 'https://two' }
  ];
  it('opens the alert on the server named in the link', () => {
    expect(resolveOpen({ url: 'dumbmonit://alert/fp1?u=https%3A%2F%2Ftwo' }, servers)).toEqual({ serverId: 's2', fingerprint: 'fp1' });
    expect(resolveOpen({ alertId: 'fp9' }, servers)).toEqual({ serverId: null, fingerprint: 'fp9' });
    expect(resolveOpen({}, servers)).toBeNull();
  });
  it('opens the alert on the server named by the push server_id', () => {
    expect(resolveOpen({ alertId: 'fp2', serverId: 's2', url: '/alerts' }, servers)).toEqual({ serverId: 's2', fingerprint: 'fp2' });
    expect(resolveOpen({ alertId: 'fp2', serverId: 'gone' }, servers)).toBeNull();
  });
  it('locks after five minutes away', () => {
    expect(lockDue(4 * 60_000)).toBe(false);
    expect(lockDue(5 * 60_000)).toBe(true);
  });
});
