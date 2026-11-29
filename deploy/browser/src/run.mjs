// Exécution d'un scénario : contexte neuf, filtre réseau, interpréteur d'étapes, capture d'écran.
import { buildDenyList, checkHost, hostOf, makeLimiter, withDeadline } from './guard.mjs';
import { originKey, startProxy } from './proxy.mjs';
import { urlPattern } from './schema.mjs';

const SHOT_MAX_BYTES = 512 * 1024;
const BLOCKED_MAX = 50;
const CLOSE_TIMEOUT_MS = 10_000;
// Résolutions DNS simultanées par passage, et délai d'un verdict (file comprise).
const MAX_RESOLUTIONS = 8;
const VERDICT_TIMEOUT_MS = 8000;
const SHOT_RESERVE_MS = 1000;

const BASE_ARGS = [
  '--disable-dev-shm-usage',
  // WebRTC ne doit pas contourner le filtre réseau (fuite d'adresses, UDP direct).
  '--force-webrtc-ip-handling-policy=disable_non_proxied_udp',
  '--webrtc-ip-handling-policy=disable_non_proxied_udp',
  '--disable-features=WebRtcHideLocalIpsWithMdns',
  // QUIC (UDP) ne passe pas par un mandataire HTTP : jamais utilisé.
  '--disable-quic',
];

// `proxy` : mandataire par défaut du navigateur partagé. Chaque contexte a le
// sien (celui du passage) ; celui-ci ne sert qu'à ce qui n'aurait pas de
// contexte, et refuse tout. La boucle locale passe aussi par lui (<-loopback>).
export function launchOptions(extraArgs = [], sandbox = false, proxy = null) {
  const opts = { headless: true, chromiumSandbox: sandbox, args: [...BASE_ARGS, ...extraArgs] };
  if (proxy) opts.proxy = { server: proxy, bypass: '<-loopback>' };
  return opts;
}

class StepError extends Error {
  constructor(kind, message, extra = {}) {
    super(message);
    this.kind = kind;
    this.extra = extra;
  }
}

const HTML_QUOTES = [
  ['&quot;', '&#39;'],
  ['&quot;', '&#x27;'],
  ['&quot;', '&apos;'],
  ['&#34;', '&#39;'],
  ['&#34;', '&#x27;'],
];

// Formes sous lesquelles une valeur peut reparaître dans une URL, un message ou
// une page : brute, encodée pour un composant d'URL (%20 ou +), encodée comme
// un formulaire (application/x-www-form-urlencoded : + pour l'espace, !'()~
// encodés), hexadécimal en minuscules, et échappée pour le HTML.
export function secretForms(value) {
  const forms = new Set([value]);
  const uri = encodeURIComponent(value);
  const form = new URLSearchParams([['', value]]).toString().slice(1);
  for (const enc of [uri, uri.replace(/%20/g, '+'), form]) {
    forms.add(enc);
    forms.add(enc.replace(/%[0-9A-F]{2}/g, (m) => m.toLowerCase()));
  }
  const amp = value.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  for (const [dq, sq] of HTML_QUOTES) forms.add(amp.replace(/"/g, dq).replace(/'/g, sq));
  forms.delete('');
  return forms;
}

// Remplace les valeurs des étapes secret:true, sous toutes leurs formes, par ***.
export function makeMasker(steps) {
  const vals = new Set();
  for (const s of steps) {
    if (s.secret && s.value) for (const f of secretForms(s.value)) vals.add(f);
  }
  const sorted = [...vals].sort((a, b) => b.length - a.length);
  return (text) => (typeof text === 'string' ? sorted.reduce((acc, v) => acc.split(v).join('***'), text) : text);
}

// URL rapportée : sans identifiants, requête ni fragment (jetons, codes d'accès).
export function bareUrl(raw) {
  const text = String(raw ?? '');
  try {
    const u = new URL(text);
    if (['http:', 'https:', 'ws:', 'wss:'].includes(u.protocol)) return `${u.protocol}//${u.host}${u.pathname}`;
    if (text === 'about:blank') return text;
    return u.protocol;
  } catch {
    return text.split(/[?#]/)[0];
  }
}

// Clé d'origine d'une URL, comparée aux refus du mandataire.
function keyOf(url) {
  try {
    const u = new URL(url);
    const port = u.port || (u.protocol === 'https:' || u.protocol === 'wss:' ? 443 : 80);
    return originKey(u.hostname, port);
  } catch {
    return null;
  }
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const withTimeout = (p, ms) => Promise.race([p, sleep(ms)]);

const firstLine = (e) => String(e?.message ?? e).split('\n')[0].slice(0, 300);

// Interroge `probe` jusqu'à ce qu'elle renvoie true ou que le délai soit écoulé.
async function poll(probe, timeoutMs) {
  const end = Date.now() + timeoutMs;
  for (;;) {
    try {
      if (await probe()) return true;
    } catch {
      // navigation en cours : on réessaie
    }
    if (Date.now() >= end) return false;
    await sleep(Math.min(250, Math.max(0, end - Date.now())));
  }
}

async function doStep(page, step, timeout) {
  const loc = (sel) => page.locator(sel).first();
  switch (step.action) {
    case 'goto': {
      let resp;
      try {
        resp = await page.goto(step.url, { timeout, waitUntil: 'load' });
      } catch (e) {
        const msg = String(e?.message ?? e);
        if (msg.includes('ERR_BLOCKED_BY_CLIENT')) throw new StepError('blocked', 'navigation blocked by the network filter');
        const code = /net::ERR_[A-Z_]+/.exec(msg);
        if (code) throw new StepError('navigation', code[0]);
        if (e?.name === 'TimeoutError') throw new StepError('navigation', `navigation timed out after ${timeout} ms`);
        throw new StepError('navigation', firstLine(e));
      }
      const status = resp ? resp.status() : null;
      if (status !== null && status >= 400) throw new StepError('navigation', `HTTP ${status}`, { status });
      return { status };
    }
    case 'click':
      await loc(step.selector).click({ timeout });
      return {};
    case 'fill':
      await loc(step.selector).fill(step.value, { timeout });
      return {};
    case 'press':
      if (step.selector) await loc(step.selector).press(step.key, { timeout });
      else await page.keyboard.press(step.key);
      return {};
    case 'select':
      await loc(step.selector).selectOption(step.value, { timeout });
      return {};
    case 'wait_for': {
      const target = step.selector !== undefined ? loc(step.selector) : page.getByText(step.text).first();
      await target.waitFor({ state: step.state, timeout });
      return {};
    }
    case 'assert_text': {
      const ok = await poll(async () => {
        const body = await loc(step.selector ?? 'body').innerText({ timeout: Math.min(2000, timeout) });
        return body.includes(step.text) !== Boolean(step.negate);
      }, timeout);
      if (!ok) throw new StepError('assertion', step.negate ? `text '${step.text}' is present` : `text '${step.text}' not found`);
      return {};
    }
    case 'assert_url': {
      const re = step.regex !== undefined ? urlPattern(step.regex) : null;
      const test = (u) => (step.equals !== undefined ? u === step.equals : step.contains !== undefined ? u.includes(step.contains) : re.test(u));
      let last = page.url();
      const ok = await poll(async () => test((last = page.url())), timeout);
      if (!ok) throw new StepError('assertion', `url '${bareUrl(last)}' does not match`);
      return {};
    }
    case 'sleep':
      await sleep(Math.min(step.ms, timeout));
      return {};
    default:
      throw new StepError('invalid', 'unknown action');
  }
}

function classify(e, step, timeout, budgetLimited) {
  if (e instanceof StepError) return e;
  if (e?.name === 'TimeoutError') {
    if (budgetLimited) return new StepError('timeout', 'total time budget exceeded');
    const what = step.selector ?? step.text ?? '';
    return new StepError('assertion', `${step.action} timed out after ${timeout} ms${what ? ` on '${what}'` : ''}`);
  }
  return new StepError('assertion', firstLine(e));
}

// La capture tient dans SHOT_RESERVE_MS après l'échéance du scénario (le serveur la lui réserve).
async function screenshot(page, steps, deadline) {
  try {
    const masks = [page.locator('input[type=password]')];
    for (const s of steps) if (s.secret && s.selector) masks.push(page.locator(s.selector));
    for (const quality of [60, 30]) {
      const left = Math.min(5000, deadline + SHOT_RESERVE_MS - Date.now());
      if (left < 200) break;
      const buf = await page.screenshot({
        type: 'jpeg',
        quality,
        mask: masks,
        maskColor: '#000000',
        timeout: left,
        animations: 'disabled',
        caret: 'hide',
      });
      if (buf.length <= SHOT_MAX_BYTES) return { mime: 'image/jpeg', base64: buf.toString('base64') };
    }
  } catch {
    // jamais de capture non masquée en repli
  }
  return null;
}

// req : requête validée (schema.mjs). deps : { shared, lookup }.
// Rend { body, closed } : le résultat tout de suite, la fermeture du contexte
// et du mandataire en tâche de fond (la place reste prise jusqu'à `closed`).
export async function executeRun(req, deps) {
  const started = Date.now();
  const deadline = started + req.timeout_ms;
  const mask = makeMasker(req.steps);
  const net = req.network;
  const guard = { denyList: buildDenyList(net.deny_cidrs), allowPrivate: net.allow_private, allowHosts: new Set(net.allow_hosts) };
  // Un verdict par hôte et par passage : le mandataire se connecte aux adresses
  // de ce verdict, la route et le mandataire voient donc la même chose.
  // Les résolutions simultanées sont plafonnées par passage, et chaque verdict
  // a un délai (file d'attente comprise) : sans verdict à temps, l'hôte est
  // refusé (fermé par défaut), jamais autorisé.
  const verdicts = new Map();
  const limit = makeLimiter(deps.maxResolutions ?? MAX_RESOLUTIONS);
  const verdictMs = deps.verdictTimeoutMs ?? VERDICT_TIMEOUT_MS;
  const refused = { ok: false, addrs: [], reason: 'unresolved' };
  const verdict = (host) => {
    const h = String(host).toLowerCase().replace(/^\[|\]$/g, '').replace(/\.$/, '');
    if (!verdicts.has(h)) {
      const pending = withDeadline(limit(() => checkHost(h, guard, deps.lookup)), verdictMs);
      verdicts.set(h, pending.catch(() => refused));
    }
    return verdicts.get(h);
  };

  const blocked = [];
  const seen = new Set();
  const record = (url, reason) => {
    const shown = mask(bareUrl(url)).slice(0, 512);
    const k = `${reason} ${shown}`;
    if (seen.has(k)) return;
    seen.add(k);
    if (blocked.length < BLOCKED_MAX) blocked.push({ url: shown, reason });
  };
  // Refus de l'étape en cours : par origine (mandataire) et pour la page principale (route).
  let stepRefused = new Map();
  let mainRefused = null;
  // Origines vers lesquelles la page principale a navigué (redirections comprises).
  const navKeys = new Set();

  let proxy = null;
  let context = null;
  const cleanup = async () => {
    if (context) await withTimeout(context.close().catch(() => {}), CLOSE_TIMEOUT_MS);
    if (proxy) await proxy.close().catch(() => {});
  };

  try {
    proxy = await startProxy({
      vet: verdict,
      onBlocked: ({ url, reason, key }) => {
        record(url, reason);
        stepRefused.set(key, reason);
      },
    });
    context = await deps.shared.newContext({
      acceptDownloads: false,
      serviceWorkers: 'block',
      ignoreHTTPSErrors: req.ignore_https_errors,
      viewport: req.viewport,
      userAgent: req.user_agent,
      permissions: [],
      // Toutes les connexions, boucle locale comprise, passent par le mandataire du passage.
      proxy: { server: proxy.url, bypass: '<-loopback>' },
    });
    let mainFrame = null;
    const isMain = (request) => {
      try {
        return request.isNavigationRequest() && mainFrame !== null && request.frame() === mainFrame;
      } catch {
        return false; // requête de service worker : pas de cadre
      }
    };
    await context.route('**/*', async (route, request) => {
      try {
        const url = request.url();
        const main = isMain(request);
        let proto;
        try {
          proto = new URL(url).protocol;
        } catch {
          record(url, 'scheme');
          if (main) mainRefused = 'navigation_scheme';
          return await route.abort('blockedbyclient');
        }
        if (proto === 'http:' || proto === 'https:') {
          // Premier filtre, qui voit l'URL complète ; le mandataire reste l'autorité.
          const v = await verdict(hostOf(url));
          if (v.ok) return await route.continue();
          record(url, v.reason);
          if (main) mainRefused = v.reason;
          return await route.abort(v.reason === 'unresolved' ? 'namenotresolved' : 'blockedbyclient');
        }
        if ((proto === 'data:' || proto === 'blob:') && !main) return await route.continue();
        if (proto === 'about:' && url === 'about:blank') return await route.continue();
        record(url, main ? 'navigation_scheme' : 'scheme');
        if (main) mainRefused = 'navigation_scheme';
        return await route.abort('blockedbyclient');
      } catch {
        await route.abort('failed').catch(() => {});
      }
    });
    await context.routeWebSocket(/.*/, async (ws) => {
      try {
        const v = await verdict(hostOf(ws.url()));
        if (v.ok) ws.connectToServer();
        else {
          record(ws.url(), v.reason);
          await ws.close();
        }
      } catch {
        await ws.close().catch(() => {});
      }
    });

    const page = await context.newPage();
    mainFrame = page.mainFrame();
    page.on('dialog', (d) => d.dismiss().catch(() => {}));
    page.on('download', (d) => d.cancel().catch(() => {}));
    page.on('request', (r) => {
      if (!isMain(r)) return;
      const k = keyOf(r.url());
      if (k) navKeys.add(k);
    });
    // La page principale a-t-elle été refusée pendant l'étape (redirection comprise) ?
    const navRefusal = () => {
      if (mainRefused) return mainRefused;
      for (const k of navKeys) if (stepRefused.has(k)) return stepRefused.get(k);
      return null;
    };

    const results = [];
    let failed = null;
    for (let i = 0; i < req.steps.length; i++) {
      const step = req.steps[i];
      const index = i + 1;
      const base = { index, action: step.action };
      if (step.name) base.name = step.name;
      if (failed) {
        results.push({ ...base, ok: null, duration_ms: 0 });
        continue;
      }
      stepRefused = new Map();
      mainRefused = null;
      const remaining = deadline - Date.now();
      const t0 = Date.now();
      let err = null;
      let extra = {};
      const timeout = Math.min(req.step_timeout_ms, Math.max(remaining, 0));
      if (remaining <= 0) err = new StepError('timeout', 'total time budget exceeded');
      else {
        try {
          extra = await doStep(page, step, timeout);
        } catch (e) {
          err = classify(e, step, timeout, remaining < req.step_timeout_ms);
        }
      }
      // Un refus de la page principale l'emporte sur l'erreur vue par le
      // navigateur (tunnel refusé, page 403 du mandataire) ; un nom qui ne se
      // résout pas reste une erreur de navigation : le site est en panne.
      const refusal = navRefusal();
      if (refusal === 'unresolved') err = new StepError('navigation', 'net::ERR_NAME_NOT_RESOLVED');
      else if (refusal) err = new StepError('blocked', 'navigation blocked by the network filter');
      const r = { ...base, ok: err === null, duration_ms: Date.now() - t0 };
      if (step.action === 'goto') {
        r.url = mask(bareUrl(page.url()));
        if (extra?.status !== undefined && extra?.status !== null && !refusal) r.status = extra.status;
      }
      if (err) {
        if (err.extra?.status !== undefined && !refusal) r.status = err.extra.status;
        r.error = mask(err.message);
        failed = { index, kind: err.kind, message: r.error };
      }
      results.push(r);
    }

    const out = {
      ok: failed === null,
      duration_ms: Date.now() - started,
      failed_step: failed ? failed.index : null,
      error: failed ? { kind: failed.kind, message: failed.message } : null,
      steps: results,
      blocked_requests: blocked,
      final_url: mask(bareUrl(page.url())),
      screenshot: null,
    };
    if (req.screenshot === 'always' || (req.screenshot === 'on_failure' && failed)) {
      out.screenshot = await screenshot(page, req.steps, Math.max(deadline, Date.now()));
    }
    return { body: out, closed: cleanup() };
  } catch (e) {
    await cleanup();
    throw e;
  }
}
