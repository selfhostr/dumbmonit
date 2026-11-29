// Scénarios réels contre une page locale. Ignorés seulement si le binaire Chromium est absent.
import test, { before, after } from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import dns from 'node:dns/promises';
import { chromium } from 'playwright';
import { executeRun, launchOptions } from '../src/run.mjs';
import { validateRun } from '../src/schema.mjs';

const DENY = ['127.0.0.0/8', '169.254.0.0/16', '::1/128', 'fe80::/10', 'fd00:ec2::254/128', '0.0.0.0/8'];
const PAGES = {
  '/login': '<html><body><form action="/home" method="get"><input id="u" name="user"><input id="p" name="pass" type="password"><button type="submit">Go</button></form></body></html>',
  '/home': '<html><body><h1>Dashboard</h1></body></html>',
  '/metadata': '<html><body><img src="http://169.254.169.254/latest/x.png"><p>page</p></body></html>',
  // Sous-ressources : une image redirigée vers les métadonnées cloud (la route
  // ne voit pas la redirection), un fetch vers une adresse refusée.
  '/sub': '<html><body><img src="/bounce"><p id="r">page</p><script>fetch("http://127.0.0.2:PORT/api").then(() => (document.getElementById("r").textContent = "leak"), () => (document.getElementById("r").textContent = "refused"));</script></body></html>',
  '/links': '<html><body><a id="go" href="/redirect">go</a></body></html>',
};
// Redirections : vers une adresse refusée (127.0.0.2, boucle locale) et vers les métadonnées.
const REDIRECTS = { '/redirect': 'http://127.0.0.2:PORT/home?token=abc', '/bounce': 'http://169.254.169.254/latest/x.png' };

let browser = null;
let skipReason = false;
let server;
let base;

before(async () => {
  try {
    browser = await chromium.launch(launchOptions());
  } catch (e) {
    skipReason = `Chromium unavailable: ${String(e.message).split('\n')[0]}`;
    return;
  }
  server = http.createServer((req, res) => {
    const path = req.url.split('?')[0];
    const port = server.address().port;
    if (REDIRECTS[path]) {
      res.writeHead(302, { location: REDIRECTS[path].replace('PORT', port) });
      res.end();
    } else if (PAGES[path]) {
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end(PAGES[path].replace('PORT', port));
    } else {
      res.writeHead(404, { 'content-type': 'text/html' });
      res.end('<html><body>missing</body></html>');
    }
  });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  base = `http://127.0.0.1:${server.address().port}`;
});

after(async () => {
  await browser?.close();
  await new Promise((r) => (server ? server.close(r) : r()));
});

// Ignoré seulement si Chromium n'a pas pu démarrer (binaire absent), jamais en dur.
const e2e = (name, fn) =>
  test(name, async (t) => {
    if (skipReason) return t.skip(skipReason);
    await fn();
  });

const run = async (body, network = {}) => {
  const { body: out, closed } = await executeRun(
    validateRun({ step_timeout_ms: 1500, timeout_ms: 20_000, network: { deny_cidrs: DENY, allow_hosts: ['127.0.0.1'], ...network }, ...body }),
    { shared: browser, lookup: dns.lookup },
  );
  await closed;
  return out;
};

e2e('scénario de connexion réussi, secrets masqués', async () => {
  const out = await run({
    screenshot: 'always',
    steps: [
      { action: 'goto', url: `${base}/login` },
      { action: 'fill', selector: '#u', value: 'alice' },
      { action: 'fill', selector: '#p', value: 's3cr3t', secret: true },
      { action: 'click', selector: 'button[type=submit]' },
      { action: 'wait_for', text: 'Dashboard' },
      { action: 'assert_text', text: 'Dashboard', selector: 'h1' },
      { action: 'assert_url', contains: '/home' },
      { action: 'assert_url', regex: '^http://[^/]+/home(\\?|$)' },
    ],
  });
  assert.equal(out.ok, true, JSON.stringify(out.steps));
  assert.equal(out.failed_step, null);
  assert.equal(out.steps.length, 8);
  assert.equal(out.steps[0].status, 200);
  // Ni requête ni fragment dans les URL rapportées.
  assert.equal(out.final_url, `${base}/home`);
  assert.ok(!JSON.stringify(out).replace(out.screenshot.base64, '').includes('s3cr3t'));
  assert.equal(out.screenshot.mime, 'image/jpeg');
  assert.ok(Buffer.from(out.screenshot.base64, 'base64').length < 512 * 1024);
});

e2e('assertion en échec : étape, ignorées, capture', async () => {
  const out = await run({
    steps: [
      { action: 'goto', url: `${base}/home` },
      { action: 'fill', selector: '#nope', value: 'topsecret', secret: true },
      { action: 'assert_text', text: 'Dashboard' },
    ],
  });
  assert.equal(out.ok, false);
  assert.equal(out.failed_step, 2);
  assert.equal(out.error.kind, 'assertion');
  assert.equal(out.steps[2].ok, null);
  assert.ok(out.screenshot);
  assert.ok(!JSON.stringify(out.error).includes('topsecret'));

  const text = await run({ steps: [{ action: 'goto', url: `${base}/home` }, { action: 'assert_text', text: 'Dashboard', negate: true }] });
  assert.equal(text.failed_step, 2);
  assert.equal(text.screenshot !== null, true);
});

e2e('page 404 : navigation', async () => {
  const out = await run({ steps: [{ action: 'goto', url: `${base}/missing` }] });
  assert.equal(out.error.kind, 'navigation');
  assert.equal(out.steps[0].status, 404);
});

e2e('adresse privée refusée sans allow_hosts : blocked', async () => {
  const out = await run({ steps: [{ action: 'goto', url: `${base}/home` }] }, { allow_hosts: [] });
  assert.equal(out.ok, false);
  assert.equal(out.error.kind, 'blocked');
  assert.equal(out.blocked_requests[0].reason, 'deny_cidr');
});

e2e('allow_private laisse passer', async () => {
  const out = await run({ steps: [{ action: 'goto', url: `${base}/home` }] }, { allow_hosts: [], allow_private: true });
  assert.equal(out.ok, true);
});

e2e('sous-ressource vers les métadonnées cloud bloquée', async () => {
  const out = await run({ steps: [{ action: 'goto', url: `${base}/metadata` }, { action: 'assert_text', text: 'page' }] });
  assert.equal(out.ok, true);
  assert.ok(out.blocked_requests.some((b) => b.url.startsWith('http://169.254.169.254/') && b.reason === 'deny_cidr'));
});

e2e('budget total dépassé : kind timeout', async () => {
  const out = await run({ timeout_ms: 1000, steps: [{ action: 'sleep', ms: 1500 }, { action: 'sleep', ms: 10 }, { action: 'sleep', ms: 10 }] });
  assert.equal(out.ok, false);
  assert.equal(out.error.kind, 'timeout');
});

e2e('redirection de la page principale vers une adresse refusée : blocked', async () => {
  const out = await run({ steps: [{ action: 'goto', url: `${base}/redirect` }, { action: 'assert_text', text: 'Dashboard' }] });
  assert.equal(out.ok, false, JSON.stringify(out));
  assert.equal(out.failed_step, 1);
  assert.equal(out.error.kind, 'blocked');
  const port = new URL(base).port;
  assert.ok(out.blocked_requests.some((b) => b.url === `http://127.0.0.2:${port}/home` && b.reason === 'deny_cidr'), JSON.stringify(out.blocked_requests));
  assert.ok(!JSON.stringify(out).includes('token=abc'));
});

e2e('redirection refusée après un clic : blocked', async () => {
  const out = await run({ steps: [{ action: 'goto', url: `${base}/links` }, { action: 'click', selector: '#go' }, { action: 'wait_for', text: 'Dashboard' }] });
  assert.equal(out.ok, false);
  assert.equal(out.error.kind, 'blocked', JSON.stringify(out));
});

e2e('sous-ressources : image redirigée et fetch vers des adresses refusées', async () => {
  const out = await run({ steps: [{ action: 'goto', url: `${base}/sub` }, { action: 'wait_for', text: 'refused' }] });
  assert.equal(out.ok, true, JSON.stringify(out));
  const port = new URL(base).port;
  assert.ok(out.blocked_requests.some((b) => b.url.startsWith('http://169.254.169.254/') && b.reason === 'deny_cidr'), JSON.stringify(out.blocked_requests));
  assert.ok(out.blocked_requests.some((b) => b.url === `http://127.0.0.2:${port}/api`), JSON.stringify(out.blocked_requests));
});

e2e('hôte qui ne se résout pas : refusé, erreur de navigation', async () => {
  const out = await run({ steps: [{ action: 'goto', url: 'http://nowhere.invalid/' }] });
  assert.equal(out.ok, false);
  assert.equal(out.error.kind, 'navigation');
  assert.match(out.error.message, /ERR_NAME_NOT_RESOLVED/);
  assert.ok(out.blocked_requests.some((b) => b.reason === 'unresolved'));
});
