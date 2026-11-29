// Mandataire du passage, sans navigateur : chaque connexion est vérifiée.
import test, { before, after } from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import { buildDenyList, checkHost } from '../src/guard.mjs';
import { BLOCKED_HEADER, splitHostPort, startProxy } from '../src/proxy.mjs';

const DENY = ['127.0.0.0/8', '169.254.0.0/16', '::1/128', '0.0.0.0/8'];
// Résolveur factice : aucun de ces noms n'existe dans le DNS réel.
const ZONE = { 'fixture.test': ['127.0.0.1'], 'rebind.test': ['127.0.0.1'], 'meta.test': ['169.254.169.254'] };
const lookup = async (h) => {
  if (!ZONE[h]) throw new Error('ENOTFOUND');
  return ZONE[h].map((address) => ({ address }));
};
const guard = { denyList: buildDenyList(DENY), allowPrivate: false, allowHosts: new Set(['fixture.test']) };

let origin;
let originPort;
let proxy;
const refusals = [];
const vetted = [];

before(async () => {
  origin = http.createServer((req, res) => {
    res.writeHead(200, { 'content-type': 'text/plain' });
    res.end(`host=${req.headers.host} path=${req.url}`);
  });
  await new Promise((r) => origin.listen(0, '127.0.0.1', r));
  originPort = origin.address().port;
  proxy = await startProxy({
    vet: (host) => {
      vetted.push(host);
      return checkHost(host, guard, lookup);
    },
    onBlocked: (b) => refusals.push(b),
  });
});

after(async () => {
  await proxy.close();
  await new Promise((r) => origin.close(r));
});

function get(url) {
  return new Promise((resolve, reject) => {
    const u = new URL(url);
    const req = http.request({ host: '127.0.0.1', port: proxy.port, path: url, headers: { host: u.host }, agent: false }, (res) => {
      let body = '';
      res.on('data', (c) => (body += c));
      res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, body }));
    });
    req.on('error', reject);
    req.end();
  });
}

function connect(authority) {
  return new Promise((resolve, reject) => {
    const req = http.request({ host: '127.0.0.1', port: proxy.port, method: 'CONNECT', path: authority, agent: false });
    req.on('connect', (res, socket) => resolve({ status: res.statusCode, headers: res.headers, socket }));
    req.on('error', reject);
    req.end();
  });
}

test('splitHostPort', () => {
  assert.deepEqual(splitHostPort('a.test:443'), { host: 'a.test', port: 443 });
  assert.deepEqual(splitHostPort('[::1]:8443'), { host: '::1', port: 8443 });
  for (const bad of ['a.test', 'a.test:0', 'a.test:70000', '::1:443', 'a b:1']) assert.equal(splitHostPort(bad), null, bad);
});

test('requête en clair : autorisée vers un hôte exempté, Host conservé', async () => {
  const r = await get(`http://fixture.test:${originPort}/ok?x=1`);
  assert.equal(r.status, 200);
  assert.equal(r.body, `host=fixture.test:${originPort} path=/ok?x=1`);
});

test('requête en clair vers une adresse refusée : 403 et refus rapporté', async () => {
  const before = refusals.length;
  for (const url of [`http://127.0.0.2:${originPort}/x`, `http://meta.test/latest/meta-data`, `http://localhost:${originPort}/`]) {
    const r = await get(url);
    assert.equal(r.status, 403, url);
    assert.ok(r.headers[BLOCKED_HEADER], url);
  }
  const got = refusals.slice(before);
  assert.deepEqual(got.map((b) => b.reason), ['deny_cidr', 'deny_cidr', 'unresolved']);
  assert.equal(got[0].key, `127.0.0.2:${originPort}`);
  assert.equal(got[1].key, 'meta.test:80');
});

test('tunnel CONNECT : refusé vers une adresse interdite, ouvert sinon', async () => {
  const denied = await connect('169.254.169.254:443');
  assert.equal(denied.status, 403);
  denied.socket.destroy();
  assert.ok(refusals.some((b) => b.url === 'https://169.254.169.254/' && b.reason === 'deny_cidr'));

  const v6 = await connect('[::1]:443');
  assert.equal(v6.status, 403);
  v6.socket.destroy();

  const ok = await connect(`fixture.test:${originPort}`);
  assert.equal(ok.status, 200);
  const body = await new Promise((resolve) => {
    let data = '';
    ok.socket.on('data', (c) => (data += c));
    ok.socket.on('end', () => resolve(data));
    ok.socket.write(`GET /tunnel HTTP/1.1\r\nHost: fixture.test\r\nConnection: close\r\n\r\n`);
  });
  assert.match(body, /path=\/tunnel/);
});

test('hôte qui ne se résout pas : refusé', async () => {
  const r = await get('http://nowhere.invalid/');
  assert.equal(r.status, 403);
  const t = await connect('nowhere.invalid:443');
  assert.equal(t.status, 403);
  t.socket.destroy();
  assert.ok(refusals.some((b) => b.key === 'nowhere.invalid:443' && b.reason === 'unresolved'));
});

test('connexion vers l’adresse vérifiée, sans seconde résolution', async () => {
  // rebind.test n'existe que pour le résolveur du filtre : la connexion
  // aboutit donc à l'adresse qu'il a rendue (refusée ici, la boucle locale).
  const r = await get(`http://rebind.test:${originPort}/`);
  assert.equal(r.status, 403);
  // Le même nom, exempté : la connexion part vers 127.0.0.1 sans DNS réel.
  guard.allowHosts.add('rebind.test');
  try {
    const ok = await get(`http://rebind.test:${originPort}/again`);
    assert.equal(ok.status, 200);
    assert.match(ok.body, /path=\/again/);
  } finally {
    guard.allowHosts.delete('rebind.test');
  }
  assert.ok(vetted.filter((h) => h === 'rebind.test').length >= 2, 'chaque connexion est vérifiée');
});
