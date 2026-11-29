import test from 'node:test';
import assert from 'node:assert/strict';
import { buildDenyList, checkHost, createLookup, isDenied, makeLimiter, normalizeIp, withDeadline } from '../src/guard.mjs';

const DENY = ['127.0.0.0/8', '169.254.0.0/16', '::1/128', 'fe80::/10', 'fd00:ec2::254/128', '0.0.0.0/8', '10.0.0.0/8'];
const list = buildDenyList(DENY);

test('adresses refusées et autorisées', () => {
  for (const a of ['127.0.0.1', '169.254.169.254', '::1', 'fe80::1', 'fd00:ec2::254', '0.0.0.0', '10.1.2.3', '::ffff:127.0.0.1', '::ffff:7f00:1', '[::1]']) {
    assert.equal(isDenied(list, a), true, a);
  }
  for (const a of ['93.184.216.34', '2606:2800:220:1:248:1893:25c8:1946', '::ffff:8.8.8.8']) {
    assert.equal(isDenied(list, a), false, a);
  }
  assert.equal(isDenied(list, 'not-an-ip'), true);
});

test('normalizeIp', () => {
  assert.equal(normalizeIp('::ffff:1.2.3.4'), '1.2.3.4');
  assert.equal(normalizeIp('fe80::1%eth0'), 'fe80::1');
});

test('CIDR invalides refusés', () => {
  for (const c of ['nope', '10.0.0.0/33', '::1/129', '10.0.0.0/', '1.2.3.4/8/9', '10.0.0.0/-1']) {
    assert.throws(() => buildDenyList([c]), /invalid CIDR/, c);
  }
});

const guard = (o = {}) => ({ denyList: list, allowPrivate: false, allowHosts: new Set(), ...o });
const fake = (addrs) => async () => addrs.map((address) => ({ address }));

test('checkHost : DNS, littéraux, allow_private et allow_hosts', async () => {
  assert.equal((await checkHost('a.test', guard(), fake(['93.184.216.34']))).ok, true);
  assert.equal((await checkHost('a.test', guard(), fake(['93.184.216.34', '10.0.0.5']))).ok, false);
  assert.equal((await checkHost('a.test', guard(), fake(['127.0.0.1']))).reason, 'deny_cidr');
  assert.equal((await checkHost('127.0.0.1', guard(), fake([]))).ok, false);
  assert.equal((await checkHost('[::1]', guard(), fake([]))).ok, false);
  assert.equal((await checkHost('127.0.0.1', guard({ allowPrivate: true }), fake([]))).ok, true);
  assert.equal((await checkHost('internal.test', guard({ allowHosts: new Set(['internal.test']) }), fake(['10.0.0.1']))).ok, true);
  const failing = async () => {
    throw new Error('ENOTFOUND');
  };
  // Un hôte qui ne se résout pas est refusé, même exempté.
  for (const g of [guard(), guard({ allowPrivate: true }), guard({ allowHosts: new Set(['gone.test']) })]) {
    const v = await checkHost('gone.test', g, failing);
    assert.deepEqual([v.ok, v.reason], [false, 'unresolved']);
  }
  assert.equal((await checkHost('empty.test', guard(), fake([]))).ok, false);
  // Les adresses sont toujours rendues : le mandataire s'y connecte, sans seconde résolution.
  assert.deepEqual((await checkHost('internal.test', guard({ allowPrivate: true }), fake(['10.0.0.1']))).addrs, ['10.0.0.1']);
  assert.deepEqual((await checkHost('a.test.', guard(), fake(['93.184.216.34']))).addrs, ['93.184.216.34']);
});

const never = () => new Promise(() => {});
const notFound = () => Promise.reject(Object.assign(new Error('nf'), { code: 'ENOTFOUND' }));
const policy = { denyList: list, allowPrivate: false, allowHosts: new Set() };

test('DNS : un résolveur muet est coupé au délai, l\'hôte est refusé', async () => {
  const lookup = createLookup({ timeoutMs: 30, tries: 1, resolver: { resolve4: never, resolve6: never }, hostsLookup: never });
  const t = Date.now();
  assert.deepEqual(await checkHost('slow.example.org', policy, lookup), { ok: false, addrs: [], reason: 'unresolved' });
  assert.ok(Date.now() - t < 1000);
});

test('DNS : resolve4 + resolve6, le système en repli pour les noms du fichier hosts', async () => {
  const both = createLookup({ resolver: { resolve4: async () => ['93.184.216.34'], resolve6: async () => ['2606:2800:220:1:248:1893:25c8:1946'] }, hostsLookup: never });
  assert.deepEqual((await both('a.example')).map((r) => r.address), ['93.184.216.34', '2606:2800:220:1:248:1893:25c8:1946']);
  const hosts = createLookup({ resolver: { resolve4: notFound, resolve6: notFound }, hostsLookup: async () => [{ address: '127.0.0.1', family: 4 }] });
  // Le nom du fichier hosts est résolu, puis jugé par deny_cidrs comme les autres.
  assert.deepEqual(await checkHost('localhost', policy, hosts), { ok: false, addrs: ['127.0.0.1'], reason: 'deny_cidr' });
  const slowHosts = createLookup({ timeoutMs: 30, resolver: { resolve4: notFound, resolve6: notFound }, hostsLookup: never });
  await assert.rejects(slowHosts('x.local'), { code: 'ETIMEOUT' });
});

test('limiteur : plafond de tâches simultanées et délai global', async () => {
  const limit = makeLimiter(2);
  let active = 0;
  let peak = 0;
  const task = async () => {
    peak = Math.max(peak, ++active);
    await new Promise((r) => setTimeout(r, 10));
    active--;
  };
  await Promise.all(Array.from({ length: 6 }, () => limit(task)));
  assert.equal(peak, 2);
  await assert.rejects(withDeadline(never(), 20), { code: 'ETIMEOUT' });
});
