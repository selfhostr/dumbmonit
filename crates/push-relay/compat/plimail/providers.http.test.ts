// What reaches APNs and FCM through the Rust relay: the HTTP-visible part of Plimail's
// src/providers/apns.test.ts and src/providers/fcm.test.ts, checked on the fakes of test/helpers.ts.
// Not portable (provider internals with an injected clock): the 40-minute APNs token renewal and the
// FCM access token expiry; the Rust unit tests cover the payloads, priorities and error mapping.
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';
import { fakeApns, fakeCiphertext, fakeFcm, jwtClaims, vapidHeader, vapidKeys } from '../test/helpers.ts';
import { INSTANCE_TOKEN, providerEnv, type RustRelay, startRelay } from './rust-relay.ts';

const DEVICE = 'ab'.repeat(32);
let relay: RustRelay;
let fcm: Awaited<ReturnType<typeof fakeFcm>>;
let apns: Awaited<ReturnType<typeof fakeApns>>;
const keys = vapidKeys();

beforeAll(async () => {
  fcm = await fakeFcm();
  apns = await fakeApns();
  relay = await startRelay({ providers: (dir) => providerEnv(dir, fcm, apns) });
});
afterAll(async () => {
  await relay?.stop();
  await Promise.all([fcm.close(), apns.close()]);
});
beforeEach(() => {
  apns.state.calls.length = 0;
  apns.state.queue.length = 0;
  apns.state.reply = { status: 200, body: '' };
  fcm.state.sends.length = 0;
  fcm.state.queue.length = 0;
  fcm.state.reply = { status: 200, body: '{}' };
});

async function register(platform: 'apns' | 'fcm', deviceToken: string, sandbox = false) {
  const res = await fetch(`${relay.url}/register`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({
      platform,
      deviceToken,
      applicationServerKey: keys.publicKey,
      ...(sandbox ? { sandbox } : {}),
    }),
  });
  expect(res.status).toBe(201);
  return ((await res.json()) as { token: string }).token;
}

function push(token: string, headers: Record<string, string>, body = fakeCiphertext(200)) {
  return fetch(`${relay.url}/push/${token}`, {
    method: 'POST',
    body,
    headers: {
      authorization: vapidHeader(keys, {
        aud: relay.origin,
        exp: Math.floor(Date.now() / 1000) + 3600,
        sub: 'mailto:a@b.c',
      }),
      'x-relay-token': INSTANCE_TOKEN,
      'content-encoding': 'aes128gcm',
      ...headers,
    },
  });
}

describe('APNs through the Rust relay', () => {
  it('posts a mutable alert carrying the ciphertext, with a token signed by the .p8 key', async () => {
    const token = await register('apns', DEVICE);
    const ciphertext = fakeCiphertext(200);
    const before = Math.floor(Date.now() / 1000);
    const res = await push(token, { ttl: '3600', urgency: 'normal', topic: 'inbox' }, ciphertext);
    expect(res.status).toBe(201);
    const call = apns.state.calls[0];
    expect(call?.server).toBe('production');
    expect(call?.headers[':path']).toBe(`/3/device/${DEVICE}`);
    expect(call?.headers['apns-topic']).toBe('sh.plimail.app');
    expect(call?.headers['apns-push-type']).toBe('alert');
    expect(call?.headers['apns-priority']).toBe('10');
    const expiration = Number(call?.headers['apns-expiration']);
    expect(expiration).toBeGreaterThanOrEqual(before + 3600);
    expect(expiration).toBeLessThanOrEqual(before + 3600 + 30);
    expect(call?.headers['apns-collapse-id']).toBe('inbox');
    expect(call?.body).toEqual({
      aps: { alert: { title: 'New mail' }, 'mutable-content': 1 },
      p: ciphertext.toString('base64url'),
    });
    const jwt = String(call?.headers.authorization).replace(/^bearer /i, '');
    // The Rust JWT header also carries typ: "JWT", which APNs ignores.
    const claims = jwtClaims(jwt, apns.publicKey, true);
    expect(claims).toMatchObject({ alg: 'ES256', kid: 'KEY1234567', iss: 'TEAM123456' });
    expect(Math.abs(Number(claims?.iat) - before)).toBeLessThanOrEqual(30);
  });

  it('uses priority 5 for low urgency, expiration 0 for TTL 0, and the sandbox gateway when asked', async () => {
    const token = await register('apns', 'cd'.repeat(32), true);
    expect((await push(token, { ttl: '0', urgency: 'very-low' })).status).toBe(201);
    const call = apns.state.calls[0];
    expect(call?.server).toBe('sandbox');
    expect(call?.headers['apns-priority']).toBe('5');
    expect(call?.headers['apns-expiration']).toBe('0');
    expect(call?.headers['apns-collapse-id']).toBeUndefined();
  });

  it.each([
    [410, '{"reason":"Unregistered"}', 410],
    [400, '{"reason":"BadDeviceToken"}', 410],
    [400, '{"reason":"DeviceTokenNotForTopic"}', 410],
    [400, '{"reason":"PayloadTooLarge"}', 502],
  ])('APNs HTTP %i %s: the instance gets %i', async (status, body, expected) => {
    const token = await register('apns', `${String(status)}${'e'.repeat(61)}${expected}`.slice(0, 64));
    apns.state.reply = { status, body };
    expect((await push(token, { ttl: '60' })).status).toBe(expected);
  });
});

describe('FCM through the Rust relay', () => {
  it('sends a data-only message carrying the base64url ciphertext, with priority, ttl and collapse key', async () => {
    const token = await register('fcm', 'fcm-device-token-provider-1');
    const ciphertext = fakeCiphertext(200);
    expect((await push(token, { ttl: '120', urgency: 'high', topic: 'inbox' }, ciphertext)).status).toBe(201);
    expect(fcm.state.sends[0]?.body).toEqual({
      message: {
        token: 'fcm-device-token-provider-1',
        data: { p: ciphertext.toString('base64url') },
        android: { priority: 'high', ttl: '120s', collapse_key: 'inbox' },
      },
    });
    expect(fcm.state.sends[0]?.body.message).not.toHaveProperty('notification');
  });

  it('maps low urgency to normal priority and leaves the collapse key out without a topic', async () => {
    const token = await register('fcm', 'fcm-device-token-provider-2');
    expect((await push(token, { ttl: '0', urgency: 'low' })).status).toBe(201);
    expect(fcm.state.sends[0]?.body.message.android).toEqual({ priority: 'normal', ttl: '0s' });
  });

  it('reuses the OAuth access token', async () => {
    const token = await register('fcm', 'fcm-device-token-provider-3');
    const calls = fcm.state.tokenCalls;
    expect((await push(token, { ttl: '60' })).status).toBe(201);
    expect((await push(token, { ttl: '60' })).status).toBe(201);
    expect(fcm.state.tokenCalls - calls).toBeLessThanOrEqual(1);
    expect(fcm.state.sends.at(-1)?.headers.authorization).toMatch(/^Bearer at-\d+$/);
  });
});
