// HTTP port of Plimail's src/app.test.ts, run against the Rust relay (crates/push-relay).
// Same cases, statuses and error messages. The in-process FakeProvider becomes the fake FCM of
// test/helpers.ts, answering what the provider would have reported:
//   gone -> 404 UNREGISTERED, retryable -> 503, refusal -> 400, throttled -> 429 + Retry-After.
// Not portable over HTTP (fake clock): the rate-limit window renewal (`now += 60_000`) and the exact
// waits (`slept`). Those are covered by the Rust unit tests (backoff.rs, limit.rs).
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it } from 'vitest';
import { fakeCiphertext, fakeFcm, vapidHeader, vapidKeys } from '../test/helpers.ts';
import { INSTANCE_TOKEN, OTHER_INSTANCE_TOKEN, providerEnv, type RustRelay, startRelay } from './rust-relay.ts';

const FCM_TOKEN = 'fcm-device-token-0123456789:abcdef';
const APNS_TOKEN = 'a'.repeat(64);

let fcm: Awaited<ReturnType<typeof fakeFcm>>;
let relay: RustRelay;
const keys = vapidKeys();

const GONE = { status: 404, body: '{"error":{"details":[{"errorCode":"UNREGISTERED"}]}}' };
const BUSY = { status: 503, body: '{"error":{"status":"UNAVAILABLE"}}' };
const REFUSED = { status: 400, body: '{"error":{"status":"INVALID_ARGUMENT"}}' };

beforeAll(async () => {
  fcm = await fakeFcm();
});
afterAll(() => fcm.close());
beforeEach(() => {
  fcm.state.sends.length = 0;
  fcm.state.queue.length = 0;
  fcm.state.reply = { status: 200, body: '{"name":"projects/p/messages/1"}' };
});

/** A fresh relay (fresh SQLite file) with FCM only, as `relay()` in app.test.ts. */
async function fresh(env: Record<string, string> = {}) {
  relay = await startRelay({ env, providers: (dir) => providerEnv(dir, fcm, null) });
  return relay;
}
afterEach(async () => {
  await relay?.stop();
});

const post = (path: string, body: unknown) =>
  fetch(`${relay.url}${path}`, {
    method: 'POST',
    body: typeof body === 'string' ? body : JSON.stringify(body),
    headers: { 'content-type': 'application/json' },
  });

async function register(over: Record<string, unknown> = {}) {
  const res = await post('/register', {
    platform: 'fcm',
    deviceToken: FCM_TOKEN,
    applicationServerKey: keys.publicKey,
    ...over,
  });
  return { res, json: (await res.json()) as { endpoint: string; token: string; error?: string } };
}

const now = () => Date.now();
const auth = (k = keys, claims: Record<string, unknown> = {}) =>
  vapidHeader(k, { aud: relay.origin, exp: Math.floor(now() / 1000) + 3600, sub: 'mailto:a@b.c', ...claims });

function push(token: string, headers: Record<string, string> = {}, body = fakeCiphertext(300)) {
  return fetch(`${relay.url}/push/${token}`, {
    method: 'POST',
    body,
    headers: {
      authorization: auth(),
      'x-relay-token': INSTANCE_TOKEN,
      ttl: '86400',
      'content-encoding': 'aes128gcm',
      ...headers,
    },
  });
}

describe('POST /register', () => {
  it('returns an endpoint on the relay origin, the same one when the device registers again', async () => {
    await fresh();
    const first = await register();
    expect(first.res.status).toBe(201);
    expect(first.json.endpoint).toBe(`${relay.origin}/push/${first.json.token}`);
    expect(first.json.token).toMatch(/^[A-Za-z0-9_-]{32}$/);
    expect(Object.keys(first.json).sort()).toEqual(['endpoint', 'token']);
    expect((await register()).json.token).toBe(first.json.token);
    expect((await register({ applicationServerKey: vapidKeys().publicKey })).json.token).not.toBe(
      first.json.token,
    );
  });

  it.each([
    ['an unknown platform', { platform: 'wns' }, 'platform must be apns or fcm'],
    [
      'a platform this relay has no credentials for',
      { platform: 'apns', deviceToken: APNS_TOKEN },
      'apns is not enabled on this relay',
    ],
    ['a malformed device token', { deviceToken: 'x y' }, 'invalid deviceToken'],
    [
      'a key that is not a P-256 point',
      { applicationServerKey: 'AAAA' },
      'applicationServerKey must be an uncompressed P-256 key, base64url',
    ],
    ['sandbox outside APNs', { sandbox: true }, 'sandbox applies to apns only'],
  ])('refuses %s', async (_name, over, error) => {
    await fresh();
    const { res, json } = await register(over);
    expect(res.status).toBe(400);
    expect(json.error).toBe(error);
  });

  it('refuses a body that is not JSON', async () => {
    await fresh();
    expect((await post('/register', 'nope')).status).toBe(400);
  });

  it('rate limits registrations per client address', async () => {
    await fresh({ PLIMAIL_RATE_REGISTER_PER_MINUTE: '2' });
    expect((await register()).res.status).toBe(201);
    expect((await register()).res.status).toBe(201);
    const third = await register();
    expect(third.res.status).toBe(429);
    expect(third.json.error).toBe('rate limited');
  });
});

describe('DELETE /register/:token', () => {
  it('needs the device token, then the endpoint is gone', async () => {
    await fresh();
    const { json } = await register();
    const del = (deviceToken: string) =>
      fetch(`${relay.url}/register/${json.token}`, { method: 'DELETE', body: JSON.stringify({ deviceToken }) });
    expect((await del('another-device-token-123456')).status).toBe(404);
    expect((await del(FCM_TOKEN)).status).toBe(204);
    expect((await push(json.token)).status).toBe(404);
  });
});

describe('POST /push/:token', () => {
  it('forwards the ciphertext untouched with TTL, Urgency and Topic, and answers 201', async () => {
    await fresh();
    const { json } = await register();
    const body = fakeCiphertext(500);
    const res = await push(json.token, { ttl: '60', urgency: 'high', topic: 'inbox' }, body);
    expect(res.status).toBe(201);
    expect(await res.text()).toBe('');
    expect(fcm.state.sends).toHaveLength(1);
    expect(fcm.state.sends[0]?.body.message).toEqual({
      token: FCM_TOKEN,
      data: { p: body.toString('base64url') },
      android: { priority: 'high', ttl: '60s', collapse_key: 'inbox' },
    });
  });

  it('defaults Urgency to normal (high priority on FCM, not the normal one of low urgencies)', async () => {
    await fresh();
    const { json } = await register();
    await push(json.token);
    expect((fcm.state.sends[0]?.body.message.android as { priority: string }).priority).toBe('high');
  });

  it('answers 404 for an unknown endpoint', async () => {
    await fresh();
    expect((await push('nope')).status).toBe(404);
  });

  it('answers 401 without a valid VAPID token and 403 for another key, sending nothing', async () => {
    await fresh();
    const { json } = await register();
    expect((await push(json.token, { authorization: '' })).status).toBe(401);
    expect((await push(json.token, { authorization: auth(keys, { aud: 'https://other' }) })).status).toBe(
      401,
    );
    expect((await push(json.token, { authorization: auth(vapidKeys()) })).status).toBe(403);
    expect(fcm.state.sends).toHaveLength(0);
  });

  it.each([
    ['no TTL', { ttl: '' }, 400],
    ['a negative TTL', { ttl: '-1' }, 400],
    ['another encoding', { 'content-encoding': 'aesgcm' }, 415],
    ['an unknown Urgency', { urgency: 'urgent' }, 400],
    ['a Topic over 32 characters', { topic: 'a'.repeat(33) }, 400],
    ['a Topic outside base64url', { topic: 'a b' }, 400],
  ])('refuses %s', async (_name, headers, status) => {
    await fresh();
    const { json } = await register();
    expect((await push(json.token, headers)).status).toBe(status);
    expect(fcm.state.sends).toHaveLength(0);
  });

  it('answers 413 above 3000 bytes and 400 for a body too short to be aes128gcm', async () => {
    await fresh();
    const { json } = await register();
    expect((await push(json.token, {}, fakeCiphertext(3000))).status).toBe(201);
    expect((await push(json.token, {}, fakeCiphertext(3001))).status).toBe(413);
    expect((await push(json.token, {}, fakeCiphertext(50))).status).toBe(400);
  });

  it('deletes the registration and answers 410 when the provider says the device is gone', async () => {
    await fresh();
    const { json } = await register();
    fcm.state.reply = GONE;
    expect((await push(json.token)).status).toBe(410);
    expect((await push(json.token)).status).toBe(404);
  });

  it('answers 502 on a provider failure, after the bounded retries, and keeps the registration', async () => {
    await fresh();
    const { json } = await register();
    fcm.state.reply = BUSY;
    expect((await push(json.token)).status).toBe(502);
    expect(fcm.state.sends).toHaveLength(3);
    fcm.state.reply = { status: 200, body: '{}' };
    expect((await push(json.token)).status).toBe(201);
  });

  it('retries a 5xx with exponential backoff and delivers once the provider recovers', async () => {
    await fresh();
    const { json } = await register();
    fcm.state.queue.push(BUSY, BUSY);
    expect((await push(json.token)).status).toBe(201);
    expect(fcm.state.sends).toHaveLength(3);
  });

  it('does not retry a refusal that will not change, such as a 400', async () => {
    await fresh();
    const { json } = await register();
    fcm.state.reply = REFUSED;
    expect((await push(json.token)).status).toBe(502);
    expect(fcm.state.sends).toHaveLength(1);
  });

  it('waits out a short Retry-After, and hands a long one back to the sender as 429', async () => {
    await fresh();
    const { json } = await register();
    fcm.state.queue.push({ status: 429, body: '{}', headers: { 'retry-after': '1' } });
    expect((await push(json.token)).status).toBe(201);
    expect(fcm.state.sends).toHaveLength(2);

    fcm.state.queue.push({ status: 429, body: '{}', headers: { 'retry-after': '120' } });
    const res = await push(json.token);
    expect(res.status).toBe(429);
    expect(res.headers.get('retry-after')).toBe('120');
    expect(fcm.state.sends).toHaveLength(3); // two minutes are not waited for while the instance holds the request
  });

  it('rate limits per endpoint, per device and per instance', async () => {
    await fresh({
      PLIMAIL_RATE_REGISTER_PER_MINUTE: '10',
      PLIMAIL_RATE_PUSH_PER_INSTANCE: '3',
      PLIMAIL_RATE_PUSH_PER_TOKEN: '2',
      PLIMAIL_RATE_PUSH_PER_DEVICE: '3',
    });
    const a = (await register()).json.token;
    const other = vapidKeys();
    const a2 = (await register({ applicationServerKey: other.publicKey })).json.token;
    const b = (await register({ deviceToken: `${FCM_TOKEN}-2` })).json.token;
    expect((await push(a)).status).toBe(201);
    expect((await push(a)).status).toBe(201);
    expect((await push(a)).status).toBe(429); // the endpoint's 2 are spent
    const viaOther = { authorization: auth(other), 'x-relay-token': OTHER_INSTANCE_TOKEN };
    expect((await push(a2, viaOther)).status).toBe(201);
    expect((await push(a2, viaOther)).status).toBe(429); // the device's 3 are spent
    expect((await push(b)).status).toBe(201);
    expect((await push(b)).status).toBe(429); // instance one's 3 are spent
    expect(fcm.state.sends).toHaveLength(4);
  });
});

describe('instance authentication', () => {
  it('refuses a push without a known instance token before looking at the endpoint', async () => {
    await fresh();
    const { json } = await register();
    for (const token of ['', 'short', 'instance-zzz-token-0123456789abcdefghij']) {
      expect((await push(json.token, { 'x-relay-token': token })).status).toBe(401);
      expect((await push('nope', { 'x-relay-token': token })).status).toBe(401);
    }
    expect(fcm.state.sends).toHaveLength(0);
    expect((await push(json.token, { 'x-relay-token': OTHER_INSTANCE_TOKEN })).status).toBe(201);
  });
});

describe('logs', () => {
  it('never carry the device token, the endpoint token, the instance token or the payload', async () => {
    await fresh();
    const { json } = await register();
    const body = fakeCiphertext(300);
    await push(json.token, { authorization: auth(vapidKeys()) }, body);
    await push(json.token, { 'x-relay-token': 'x'.repeat(40) }, body);
    fcm.state.reply = REFUSED;
    await push(json.token, {}, body);
    fcm.state.reply = GONE;
    await push(json.token, {}, body);
    const text = relay.logs();
    const order = [
      'vapid refused',
      'instance token refused',
      'provider refused',
      'device gone, registration deleted',
    ].map((msg) => text.indexOf(msg));
    expect(order.every((i) => i >= 0)).toBe(true);
    expect([...order].sort((x, y) => x - y)).toEqual(order);
    for (const secret of [
      FCM_TOKEN,
      json.token,
      INSTANCE_TOKEN,
      body.toString('base64url'),
      body.toString('base64'),
    ]) {
      expect(text).not.toContain(secret);
    }
    // A short hash still lets an operator follow one device across lines.
    const devices = [...text.matchAll(/device=([0-9a-f]{12})/g)].map((m) => m[1]);
    expect(devices.length).toBeGreaterThanOrEqual(3);
    expect(new Set(devices).size).toBe(1);
  });
});

describe('health', () => {
  it('answers {"ok":true} on /health, as Plimail does', async () => {
    await fresh();
    const res = await fetch(`${relay.url}/health`);
    expect(res.status).toBe(200);
    expect(await res.text()).toBe('{"ok":true}');
  });
});
