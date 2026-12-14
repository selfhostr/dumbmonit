// Plimail's test/e2e.test.ts against the Rust relay: packages/push (web-push, HTTPS) -> HTTPS front ->
// Rust relay -> fake FCM (HTTP/1.1) or fake APNs (cleartext HTTP/2) -> fake device, which decrypts.
// The only change: the device registers over HTTP instead of in process.
import { randomBytes } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { globalAgent } from 'node:https';
import {
  deviceBody,
  MAX_XWING_PAYLOAD_JSON_BYTES,
  mobileNewMailPayload,
  newMailPayload,
  openXWing,
  type PushSender,
  webPushSender,
  xwingKeyPair,
} from '@plimail/push';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { decryptAes128gcm, deviceKeys, fakeApns, fakeFcm, vapidKeys } from '../test/helpers.ts';
import { INSTANCE_TOKEN, providerEnv, type RustRelay, startRelay } from './rust-relay.ts';

const cert = readFileSync(new URL('../test/fixtures/localhost.crt', import.meta.url));
const key = readFileSync(new URL('../test/fixtures/localhost.key', import.meta.url));

let relay: RustRelay;
let fcm: Awaited<ReturnType<typeof fakeFcm>>;
let apnsFake: Awaited<ReturnType<typeof fakeApns>>;
let previousCa: unknown;
const vapid = vapidKeys();
const vapidConfig = { publicKey: vapid.publicKey, privateKey: vapid.privateKey, subject: 'mailto:admin@example.org' };
let sender: PushSender;
let senderWithoutToken: PushSender;

beforeAll(async () => {
  fcm = await fakeFcm();
  apnsFake = await fakeApns();
  relay = await startRelay({ tls: { key, cert }, providers: (dir) => providerEnv(dir, fcm, apnsFake) });
  sender = webPushSender(vapidConfig, { origin: relay.origin, token: INSTANCE_TOKEN }, { allowLocal: true });
  senderWithoutToken = webPushSender(vapidConfig, null, { allowLocal: true });
  previousCa = globalAgent.options.ca;
  globalAgent.options.ca = cert;
});

afterAll(async () => {
  globalAgent.options.ca = previousCa as typeof globalAgent.options.ca;
  await relay?.stop();
  await Promise.all([fcm.close(), apnsFake.close()]);
});

async function registerDevice(body: Record<string, unknown>) {
  const res = await fetch(`${relay.url}/register`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ applicationServerKey: vapid.publicKey, ...body }),
  });
  expect(res.status).toBe(201);
  return (await res.json()) as { endpoint: string };
}

describe('end to end, Rust relay', () => {
  const payload = newMailPayload(
    [{ id: 'm1', fromName: 'Alice', fromEmail: 'alice@example.org', subject: 'Lunch?' }],
    1,
  );

  it('FCM: the device receives the exact ciphertext and decrypts the new-mail payload', async () => {
    const device = deviceKeys();
    const { endpoint } = await registerDevice({ platform: 'fcm', deviceToken: 'fcm-device-token-e2e-0001' });
    expect(endpoint.startsWith(`${relay.origin}/push/`)).toBe(true);
    await sender({ endpoint, p256dh: device.p256dh, auth: device.auth }, JSON.stringify(payload));

    const sent = fcm.state.sends.at(-1)?.body.message as { token: string; data: { p: string } };
    expect(sent.token).toBe('fcm-device-token-e2e-0001');
    const clear = decryptAes128gcm(Buffer.from(sent.data.p, 'base64url'), device);
    expect(JSON.parse(clear.toString('utf8'))).toEqual(payload);
  });

  it('APNs: the Notification Service Extension gets the ciphertext and decrypts it', async () => {
    const device = deviceKeys();
    const token = 'cd'.repeat(32);
    const { endpoint } = await registerDevice({ platform: 'apns', deviceToken: token, sandbox: true });
    await sender({ endpoint, p256dh: device.p256dh, auth: device.auth }, JSON.stringify(payload));

    const call = apnsFake.state.calls.at(-1);
    expect(call?.server).toBe('sandbox');
    expect(call?.headers[':path']).toBe(`/3/device/${token}`);
    expect(call?.headers['apns-topic']).toBe('sh.plimail.app');
    const clear = decryptAes128gcm(Buffer.from(String(call?.body.p), 'base64url'), device);
    expect(JSON.parse(clear.toString('utf8'))).toEqual(payload);
  });

  it('APNs: the largest push with the X-Wing layer passes the relay and fits APNs, and opens on the phone', async () => {
    const device = deviceKeys();
    const xwing = xwingKeyPair(randomBytes(32));
    const token = 'ab'.repeat(32);
    const { endpoint } = await registerDevice({ platform: 'apns', deviceToken: token });
    const big = mobileNewMailPayload(
      '6f1c2a3b-4d5e-4f60-8a7b-9c0d1e2f3a4b',
      'INBOX',
      [
        {
          id: '0190f3c2-9a1b-7c3d-8e4f-5a6b7c8d9e0f',
          fromName: 'É'.repeat(900),
          fromEmail: null,
          subject: '😀'.repeat(900),
        },
      ],
      Number.MAX_SAFE_INTEGER,
      true,
      Number.MAX_SAFE_INTEGER,
      'Le texte du message '.repeat(100),
      MAX_XWING_PAYLOAD_JSON_BYTES,
    );
    const target = {
      id: 'i1',
      endpoint,
      p256dh: device.p256dh,
      auth: device.auth,
      previews: true,
      xwing: Buffer.from(xwing.publicKey).toString('base64url'),
    };
    const body = deviceBody(target, JSON.stringify(big), { warn: () => {} }, 'u1');
    expect(Buffer.isBuffer(body)).toBe(true);
    await sender(target, body);

    const call = apnsFake.state.calls.at(-1);
    expect(call?.server).toBe('production');
    expect(call?.headers[':path']).toBe(`/3/device/${token}`);
    expect(Buffer.byteLength(JSON.stringify(call?.body))).toBeLessThanOrEqual(4096);
    const frame = decryptAes128gcm(Buffer.from(String(call?.body.p), 'base64url'), device);
    expect(JSON.parse(openXWing(xwing.seed, frame).toString('utf8'))).toEqual(big);
  });

  it('an uninstalled app makes the sender see 410, so packages/push drops the subscription', async () => {
    const device = deviceKeys();
    const { endpoint } = await registerDevice({ platform: 'fcm', deviceToken: 'fcm-device-token-e2e-gone' });
    fcm.state.reply = { status: 404, body: '{"error":{"details":[{"errorCode":"UNREGISTERED"}]}}' };
    try {
      await expect(sender({ endpoint, p256dh: device.p256dh, auth: device.auth }, '{}')).rejects.toMatchObject({
        statusCode: 410,
      });
      await expect(sender({ endpoint, p256dh: device.p256dh, auth: device.auth }, '{}')).rejects.toMatchObject({
        statusCode: 404,
      });
    } finally {
      fcm.state.reply = { status: 200, body: '{}' };
    }
  });

  it('APNs 410 Unregistered also reaches the sender as 410', async () => {
    const device = deviceKeys();
    const { endpoint } = await registerDevice({ platform: 'apns', deviceToken: 'ef'.repeat(32) });
    apnsFake.state.queue.push({ status: 410, body: '{"reason":"Unregistered"}' });
    await expect(sender({ endpoint, p256dh: device.p256dh, auth: device.auth }, '{}')).rejects.toMatchObject({
      statusCode: 410,
    });
  });

  it('rides out FCM 503 and 429 with backoff, and the device still gets the message', async () => {
    const device = deviceKeys();
    const { endpoint } = await registerDevice({ platform: 'fcm', deviceToken: 'fcm-device-token-e2e-busy' });
    const before = fcm.state.sends.length;
    fcm.state.queue.push({ status: 503, body: '{}' }, { status: 429, body: '{}', headers: { 'retry-after': '0' } });
    await sender({ endpoint, p256dh: device.p256dh, auth: device.auth }, JSON.stringify(payload));
    expect(fcm.state.sends.length - before).toBe(3);
    const sent = fcm.state.sends.at(-1)?.body.message as { data: { p: string } };
    expect(JSON.parse(decryptAes128gcm(Buffer.from(sent.data.p, 'base64url'), device).toString())).toEqual(
      payload,
    );
  });

  it('an instance without the relay token is refused 401 and nothing reaches FCM', async () => {
    const device = deviceKeys();
    const { endpoint } = await registerDevice({ platform: 'fcm', deviceToken: 'fcm-device-token-e2e-nokey' });
    const before = fcm.state.sends.length;
    await expect(
      senderWithoutToken({ endpoint, p256dh: device.p256dh, auth: device.auth }, '{}'),
    ).rejects.toMatchObject({ statusCode: 401 });
    expect(fcm.state.sends.length).toBe(before);
  });
});
