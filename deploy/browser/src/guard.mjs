// Filtre SSRF : adresses refusées (deny_cidrs) et résolution DNS.
import { BlockList, isIP } from 'node:net';
import dns from 'node:dns/promises';

// Normalise une adresse : retire les crochets IPv6 et la zone, remplace ::ffff:a.b.c.d par a.b.c.d.
export function normalizeIp(addr) {
  let a = String(addr).trim();
  if (a.startsWith('[') && a.endsWith(']')) a = a.slice(1, -1);
  const zone = a.indexOf('%');
  if (zone >= 0) a = a.slice(0, zone);
  const m = /^::ffff:(\d+\.\d+\.\d+\.\d+)$/i.exec(a);
  if (m) return m[1];
  // Forme hexadécimale ::ffff:7f00:1
  const h = /^::ffff:([0-9a-f]{1,4}):([0-9a-f]{1,4})$/i.exec(a);
  if (h) {
    const hi = parseInt(h[1], 16);
    const lo = parseInt(h[2], 16);
    return `${hi >> 8}.${hi & 255}.${lo >> 8}.${lo & 255}`;
  }
  return a;
}

// Construit la liste de blocage ; lève une Error sur un CIDR invalide.
export function buildDenyList(cidrs) {
  const list = new BlockList();
  for (const c of cidrs) {
    const [addr, bits, extra] = String(c).split('/');
    const fam = isIP(addr);
    const max = fam === 4 ? 32 : 128;
    const prefix = bits === undefined ? max : Number(bits);
    if (!fam || extra !== undefined || !Number.isInteger(prefix) || prefix < 0 || prefix > max || bits === '') {
      throw new Error(`invalid CIDR '${String(c).slice(0, 64)}'`);
    }
    list.addSubnet(addr, prefix, fam === 4 ? 'ipv4' : 'ipv6');
  }
  return list;
}

export function isDenied(list, addr) {
  const ip = normalizeIp(addr);
  const fam = isIP(ip);
  if (!fam) return true; // ce n'est pas une adresse : par prudence, refusé
  return list.check(ip, fam === 4 ? 'ipv4' : 'ipv6');
}

export function hostOf(url) {
  return new URL(url).hostname.toLowerCase().replace(/^\[|\]$/g, '');
}

// Rejette après `ms` si `promise` n'est pas réglée (la minuterie ne retient pas le processus).
export function withDeadline(promise, ms) {
  let timer;
  const limit = new Promise((_, reject) => {
    timer = setTimeout(() => reject(Object.assign(new Error('timeout'), { code: 'ETIMEOUT' })), ms);
    timer.unref?.();
  });
  return Promise.race([promise, limit]).finally(() => clearTimeout(timer));
}

// Limite le nombre de tâches simultanées ; les autres attendent leur tour.
export function makeLimiter(max) {
  let active = 0;
  const queue = [];
  const next = () => {
    if (active >= max || queue.length === 0) return;
    active++;
    const { task, resolve, reject } = queue.shift();
    task().then(resolve, reject).finally(() => {
      active--;
      next();
    });
  };
  return (task) =>
    new Promise((resolve, reject) => {
      queue.push({ task, resolve, reject });
      next();
    });
}

// Résolveur de noms à délai borné. Interroge d'abord le DNS (resolve4 + resolve6,
// `timeout` et `tries` par requête), puis, si le DNS ne connaît pas le nom, le
// système (`lookup`, qui lit /etc/hosts : localhost, noms du conteneur), sous un
// délai de `timeoutMs`. Même signature que dns.lookup(h, { all: true }). Un échec
// ou un dépassement lève : l'appelant refuse alors l'hôte (fermé par défaut).
export function createLookup({
  timeoutMs = 3000,
  tries = 2,
  resolver = new dns.Resolver({ timeout: timeoutMs, tries }),
  hostsLookup = dns.lookup,
} = {}) {
  return async (host) => {
    const [v4, v6] = await Promise.allSettled([
      withDeadline(resolver.resolve4(host), timeoutMs * tries),
      withDeadline(resolver.resolve6(host), timeoutMs * tries),
    ]);
    const found = [
      ...(v4.status === 'fulfilled' ? v4.value : []),
      ...(v6.status === 'fulfilled' ? v6.value : []),
    ].map((address) => ({ address }));
    if (found.length > 0) return found;
    // Un DNS qui ne répond pas ne mérite pas une seconde attente.
    const slow = [v4, v6].some((r) => r.status === 'rejected' && r.reason?.code === 'ETIMEOUT');
    if (slow) throw Object.assign(new Error('dns timeout'), { code: 'ETIMEOUT' });
    return withDeadline(hostsLookup(host, { all: true, verbatim: true }), timeoutMs);
  };
}

let shared = null;
function defaultLookup() {
  return (shared ??= createLookup());
}

// Résout un hôte (littéral IP ou nom). Renvoie la liste des adresses, [] si échec.
export async function resolveHost(host, lookup = defaultLookup()) {
  const h = host.replace(/^\[|\]$/g, '');
  if (isIP(normalizeIp(h))) return [normalizeIp(h)];
  try {
    const res = await lookup(h, { all: true, verbatim: true });
    return res.map((r) => normalizeIp(r.address));
  } catch {
    return [];
  }
}

// Verdict pour un hôte : { ok, addrs, reason }. Le nom est toujours résolu : le
// mandataire se connecte à ces adresses-là, jamais à une seconde résolution.
// Un hôte qui ne se résout pas est refusé ; avec allow_private ou allow_hosts,
// les adresses ne sont pas comparées à deny_cidrs.
export async function checkHost(host, { denyList, allowPrivate, allowHosts }, lookup) {
  const h = host.toLowerCase().replace(/^\[|\]$/g, '').replace(/\.$/, '');
  const addrs = await resolveHost(h, lookup);
  if (addrs.length === 0 || addrs.some((a) => !isIP(a))) return { ok: false, addrs: [], reason: 'unresolved' };
  if (allowPrivate || allowHosts.has(h)) return { ok: true, addrs, reason: null };
  if (addrs.some((a) => isDenied(denyList, a))) return { ok: false, addrs, reason: 'deny_cidr' };
  return { ok: true, addrs, reason: null };
}
