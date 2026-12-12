import { beforeEach, describe, expect, it, vi } from 'vitest';
import { calls, handlers, store } from './stubs/dm-native';
import { ApiError, setUnauthorizedHandler } from '../src/api/client';
import { completePairing } from '../src/api/pairing';
import { ackAlert, listAlerts } from '../src/api';
import { addServer, removeServer, resetForTests } from '../src/session/servers';
import { performNotificationAction } from '../src/api/actions';

const PIN = 'sha256//+/+/+/+/+/+/+/+/+/+/+/+/+/+/+/+/+/+/+/+/+/8=';

function reply(status: number, body: unknown) {
  handlers.pinnedFetch = async () => ({ status, headers: {}, body: body === undefined ? '' : JSON.stringify(body) });
}

beforeEach(async () => {
  calls.length = 0;
  resetForTests();
  setUnauthorizedHandler(null);
  store.clear();
  await addServer({ id: 'srv1', name: 'h', baseUrl: 'https://h:8443', pin: PIN, token: 'dmd_secret' });
});

describe('API adapter (web modules over the pinned transport)', () => {
  it('calls the web listAlerts with the device key, the pin and no cookie', async () => {
    reply(200, [{ fingerprint: 'f' }]);
    const alerts = await listAlerts();
    expect(alerts).toHaveLength(1);
    const [url, init, pin] = calls[0] as [string, { method: string; headers: Record<string, string> }, string];
    expect(url).toBe('https://h:8443/api/alerts');
    expect(pin).toBe(PIN);
    expect(init.method).toBe('GET');
    expect(init.headers.authorization).toBe('Bearer dmd_secret');
    expect(init.headers['x-requested-with']).toBe('DumbMonit');
    expect(Object.keys(init.headers).some((h) => h.toLowerCase() === 'cookie')).toBe(false);
  });

  it('sends JSON bodies for writes (ackAlert)', async () => {
    reply(200, { fingerprint: 'a/b' });
    await ackAlert('a/b', { duration_secs: 3600, note: 'on it' });
    const [url, init] = calls[0] as [string, { method: string; body: string; headers: Record<string, string> }];
    expect(url).toBe('https://h:8443/api/alerts/a%2Fb/ack');
    expect(init.method).toBe('POST');
    expect(JSON.parse(init.body)).toEqual({ duration_secs: 3600, note: 'on it' });
    expect(init.headers['content-type']).toBe('application/json');
  });

  it('turns an anticipated 404 into an empty list (web behaviour kept)', async () => {
    reply(404, { error: 'nope' });
    expect(await listAlerts()).toEqual([]);
  });

  it('does not treat a 403 (browser-only route, step-up) as a revoked key', async () => {
    const handler = vi.fn();
    setUnauthorizedHandler(handler);
    reply(403, { error: 'The mobile app cannot manage accounts' });
    await expect(listAlerts()).rejects.toBeInstanceOf(ApiError);
    expect(handler).not.toHaveBeenCalled();
  });

  it('calls the unauthorized handler on 401 and throws an ApiError', async () => {
    const handler = vi.fn();
    setUnauthorizedHandler(handler);
    reply(401, { error: 'expired' });
    await expect(listAlerts()).rejects.toBeInstanceOf(ApiError);
    expect(handler).toHaveBeenCalledTimes(1);
    expect(handler.mock.calls[0][0].baseUrl).toBe('https://h:8443');
  });

  it('maps a pin mismatch to a status 0 ApiError with code pin_mismatch', async () => {
    handlers.pinnedFetch = async () => {
      throw Object.assign(new Error('pin'), { code: 'PIN_MISMATCH' });
    };
    const failure = await listAlerts().catch((e: unknown) => e as ApiError);
    expect(failure).toBeInstanceOf(ApiError);
    expect((failure as ApiError).status).toBe(0);
    expect((failure as ApiError).code).toBe('pin_mismatch');
  });

  it('maps network errors to an unreachable ApiError', async () => {
    handlers.pinnedFetch = async () => {
      throw Object.assign(new Error('x'), { code: 'NETWORK' });
    };
    const failure = (await listAlerts().catch((e: unknown) => e)) as ApiError;
    expect(failure.unreachable).toBe(true);
  });
});

describe('pairing', () => {
  it('exchanges the code in token mode, without a key', async () => {
    reply(200, { token: 'dmd_new', session_id: '7', server_id: 'sid', idle_days: 90, user: { username: 'noe' } });
    const done = await completePairing({ baseUrl: 'https://p:1', code: 'C0DE', pin: null }, 'Phone');
    expect(done.token).toBe('dmd_new');
    const [url, init, pin] = calls[0] as [string, { body: string; headers: Record<string, string> }, string | null];
    expect(url).toBe('https://p:1/api/auth/mobile/complete');
    expect(pin).toBeNull();
    expect(JSON.parse(init.body)).toEqual({ code: 'C0DE', device_name: 'Phone', mode: 'token' });
    expect(init.headers.authorization).toBeUndefined();
  });
});

describe('native mirror of the servers', () => {
  it('writes the per-server keys the extensions read, and removes them', async () => {
    expect(store.get('server:srv1:url')).toBe('https://h:8443');
    expect(store.get('server:srv1:token')).toBe('dmd_secret');
    expect(store.get('server:srv1:pin')).toBe(PIN);
    expect(store.get('servers:active')).toBe('srv1');

    await addServer({ id: 'srv2', name: 'p', baseUrl: 'http://p:8080', pin: null, token: 'dmd_two' });
    expect(store.get('servers:active')).toBe('srv2');
    expect(store.has('server:srv2:pin')).toBe(false);

    await removeServer('srv2');
    expect(store.has('server:srv2:url')).toBe(false);
    expect(store.has('server:srv2:token')).toBe(false);
    expect(store.get('servers:active')).toBe('srv1');
    await removeServer('srv1');
    expect(store.has('servers:active')).toBe(false);
  });
});

describe('notification actions', () => {
  it('acknowledges on the server named by the push', async () => {
    reply(200, {});
    await performNotificationAction({ action: 'ack', alertId: 'a/b', serverId: 'srv1' });
    const [url, init] = calls[0] as [string, { method: string; body: string }];
    expect(url).toBe('https://h:8443/api/alerts/a%2Fb/ack');
    expect(init.method).toBe('POST');
  });

  it('mutes the monitor for one hour with a maintenance window', async () => {
    reply(201, {});
    await performNotificationAction({ action: 'mute', alertId: 'fp', serverId: 'srv1', targetId: '12' });
    const [url, init] = calls[0] as [string, { body: string }];
    expect(url).toBe('https://h:8443/api/alerts/silences');
    const body = JSON.parse(init.body);
    expect(body.target_id).toBe(12);
    expect(body.schedule.kind).toBe('once');
    expect(Date.parse(body.schedule.ends_at) - Date.parse(body.schedule.starts_at)).toBe(3600_000);
  });
});
