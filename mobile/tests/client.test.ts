import { beforeEach, describe, expect, it, vi } from 'vitest';
import { calls, handlers } from './stubs/dm-native';
import { ApiError, setUnauthorizedHandler } from '../src/api/client';
import { completePairing } from '../src/api/pairing';
import { ackAlert, listAlerts } from '../src/api';
import { addServer, resetForTests } from '../src/session/servers';

const PIN = 'cd'.repeat(32);

function reply(status: number, body: unknown) {
  handlers.pinnedFetch = async () => ({ status, headers: {}, body: body === undefined ? '' : JSON.stringify(body) });
}

beforeEach(async () => {
  calls.length = 0;
  resetForTests();
  setUnauthorizedHandler(null);
  await addServer({ name: 'h', baseUrl: 'https://h:8443', pin: PIN, token: 'dmd_secret' });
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
    reply(200, { token: 'dmd_new', session_id: 7, user: { username: 'noe' } });
    const done = await completePairing({ baseUrl: 'https://p:1', code: 'C0DE', pin: null }, 'Phone');
    expect(done.token).toBe('dmd_new');
    const [url, init, pin] = calls[0] as [string, { body: string; headers: Record<string, string> }, string | null];
    expect(url).toBe('https://p:1/api/auth/mobile/complete');
    expect(pin).toBeNull();
    expect(JSON.parse(init.body)).toEqual({ code: 'C0DE', device_name: 'Phone', mode: 'token' });
    expect(init.headers.authorization).toBeUndefined();
  });
});
