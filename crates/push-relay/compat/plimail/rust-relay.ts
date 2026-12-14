// Starts the Rust relay (crates/push-relay) as a child process for Plimail's test suite.
// Copied by run-plimail-tests.sh into plimail/apps/push-relay/test-rust/, next to Plimail's own test/.
import { type ChildProcess, spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { request as httpRequest } from 'node:http';
import { createServer as createHttpsServer, type Server as HttpsServer } from 'node:https';
import { type AddressInfo, createServer as createNetServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import type { fakeApns, fakeFcm } from '../test/helpers.ts';

const BIN = process.env.RELAY_BIN;

export const INSTANCE_TOKEN = 'instance-one-token-0123456789abcdefghij';
export const OTHER_INSTANCE_TOKEN = 'instance-two-token-0123456789abcdefghij';

const sha256 = (token: string) => createHash('sha256').update(token).digest('hex');

/** RELAY_INSTANCES for the two test instances, as in app.test.ts. */
export const INSTANCES = `one:${sha256(INSTANCE_TOKEN)},two:${sha256(OTHER_INSTANCE_TOKEN)}`;

export type RustRelay = {
  /** Plain HTTP address the relay listens on (127.0.0.1, random port). */
  url: string;
  /** RELAY_PUBLIC_URL: endpoints are built on it and VAPID `aud` must equal it. */
  origin: string;
  /** Everything the relay wrote to stdout and stderr so far. */
  logs: () => string;
  stop: () => Promise<void>;
};

async function freePort(): Promise<number> {
  const server = createNetServer();
  await new Promise<void>((r) => server.listen(0, '127.0.0.1', r));
  const { port } = server.address() as AddressInfo;
  await new Promise<void>((r) => server.close(() => r()));
  return port;
}

/** The variables of Plimail's relay.env pointing at the fake APNs and FCM of test/helpers.ts. */
export function providerEnv(
  dir: string,
  fcm: Awaited<ReturnType<typeof fakeFcm>> | null,
  apns: Awaited<ReturnType<typeof fakeApns>> | null,
): Record<string, string> {
  const env: Record<string, string> = {};
  if (fcm) {
    const file = join(dir, 'fcm-service-account.json');
    writeFileSync(file, fcm.serviceAccount);
    Object.assign(env, { FCM_SERVICE_ACCOUNT_FILE: file, FCM_URL: fcm.url });
  }
  if (apns) {
    const file = join(dir, 'apns.p8');
    writeFileSync(file, apns.config.privateKey);
    Object.assign(env, {
      APNS_TEAM_ID: apns.config.teamId,
      APNS_KEY_ID: apns.config.keyId,
      APNS_KEY_FILE: file,
      APNS_BUNDLE_ID: apns.config.bundleId,
      APNS_URL: apns.config.productionUrl,
      APNS_SANDBOX_URL: apns.config.sandboxUrl,
    });
  }
  return env;
}

/** An HTTPS front for the relay: web-push only speaks HTTPS, as in e2e.test.ts. */
async function tlsFront(tls: { key: Buffer; cert: Buffer }, target: () => string) {
  const server: HttpsServer = createHttpsServer(tls, (req, res) => {
    const upstream = new URL(target());
    const forward = httpRequest(
      { host: upstream.hostname, port: upstream.port, method: req.method, path: req.url, headers: req.headers },
      (answer) => {
        res.writeHead(answer.statusCode ?? 502, answer.headers);
        answer.pipe(res);
      },
    );
    forward.on('error', () => res.writeHead(502).end());
    req.pipe(forward);
  });
  await new Promise<void>((r) => server.listen(0, '127.0.0.1', r));
  const { port } = server.address() as AddressInfo;
  return { origin: `https://localhost:${port}`, close: () => new Promise<void>((r) => server.close(() => r())) };
}

/**
 * Spawns the relay with Plimail's variables (`env`), a fresh SQLite file and the two test instances,
 * and waits for GET /health. With `tls`, RELAY_PUBLIC_URL is an HTTPS front on localhost.
 */
export async function startRelay(
  opts: {
    env?: Record<string, string>;
    tls?: { key: Buffer; cert: Buffer };
    providers?: (dir: string) => Record<string, string>;
  } = {},
): Promise<RustRelay> {
  if (!BIN) throw new Error('RELAY_BIN must point at the dumbmonit-push-relay binary');
  const dir = mkdtempSync(join(tmpdir(), 'rust-relay-'));
  const port = await freePort();
  const url = `http://127.0.0.1:${port}`;
  const front = opts.tls ? await tlsFront(opts.tls, () => url) : null;
  const origin = front?.origin ?? 'https://push.example.org';
  const env: Record<string, string> = {
    PATH: process.env.PATH ?? '/usr/bin:/bin',
    NO_COLOR: '1',
    RUST_LOG: 'info',
    RELAY_LISTEN: `127.0.0.1:${port}`,
    RELAY_PUBLIC_URL: origin,
    RELAY_DB: join(dir, 'relay.sqlite'),
    RELAY_INSTANCES: INSTANCES,
    // The default 10 per minute would trip across tests that share one relay and one client address.
    PLIMAIL_RATE_REGISTER_PER_MINUTE: '1000',
    ...(opts.providers ? opts.providers(dir) : {}),
    ...opts.env,
  };
  let output = '';
  const child: ChildProcess = spawn(BIN, [], { env, stdio: ['ignore', 'pipe', 'pipe'] });
  child.stdout?.on('data', (chunk) => {
    output += chunk;
  });
  child.stderr?.on('data', (chunk) => {
    output += chunk;
  });
  let exited = false;
  child.on('exit', () => {
    exited = true;
  });

  const deadline = Date.now() + 15_000;
  for (;;) {
    if (exited) throw new Error(`relay exited at startup:\n${output}`);
    try {
      const res = await fetch(`${url}/health`);
      if (res.ok) break;
    } catch {}
    if (Date.now() > deadline) {
      child.kill('SIGKILL');
      throw new Error(`relay not healthy after 15 s:\n${output}`);
    }
    await new Promise((r) => setTimeout(r, 50));
  }

  return {
    url,
    origin,
    logs: () => output,
    stop: async () => {
      if (!exited) {
        const gone = new Promise<void>((r) => child.once('exit', () => r()));
        child.kill('SIGTERM');
        await gone;
      }
      await front?.close();
      rmSync(dir, { recursive: true, force: true });
    },
  };
}
