// Mandataire HTTP/CONNECT local : le seul chemin réseau de Chromium.
//
// Chaque connexion du navigateur (page, redirection, sous-ressource, fetch,
// WebSocket) passe par ici. L'hôte est résolu par le mandataire lui-même,
// chaque adresse est vérifiée, puis la connexion part vers l'adresse vérifiée :
// pas de seconde résolution, donc pas de rebinding DNS possible.
import http from 'node:http';
import net from 'node:net';

const CONNECT_TIMEOUT_MS = 10_000;
const IDLE_TIMEOUT_MS = 120_000;
// En-têtes propres au saut client -> mandataire, jamais transmis.
const HOP_HEADERS = new Set(['proxy-connection', 'proxy-authorization', 'connection', 'keep-alive', 'te', 'trailer', 'upgrade']);
// Marque des refus du mandataire, lue par run.mjs (avec la liste des refus, jamais seule).
export const BLOCKED_HEADER = 'x-dumbmonit-blocked';

// Sépare « hôte:port » (CONNECT) ; IPv6 entre crochets. null si illisible.
export function splitHostPort(authority) {
  const m = /^\[([0-9a-fA-F:.]+)\]:(\d{1,5})$/.exec(authority) ?? /^([^:\[\]\s]+):(\d{1,5})$/.exec(authority);
  if (!m) return null;
  const port = Number(m[2]);
  if (port < 1 || port > 65535) return null;
  return { host: m[1].toLowerCase(), port };
}

// Clé d'origine partagée avec run.mjs : « hôte:port », port par défaut explicite.
export function originKey(host, port) {
  return `${String(host).toLowerCase().replace(/^\[|\]$/g, '')}:${port}`;
}

// Connexion TCP vers la première adresse vérifiée qui répond.
function connectAny(addrs, port) {
  return new Promise((resolve, reject) => {
    let i = 0;
    const next = (lastErr) => {
      if (i >= addrs.length) return reject(lastErr ?? new Error('no address'));
      const addr = addrs[i++];
      // Littéral IP : net.connect ne fait aucune résolution.
      const sock = net.connect({ host: addr, port, family: net.isIP(addr) });
      const timer = setTimeout(() => sock.destroy(new Error('connect timeout')), CONNECT_TIMEOUT_MS);
      sock.once('connect', () => {
        clearTimeout(timer);
        sock.removeAllListeners('error');
        resolve(sock);
      });
      sock.once('error', (e) => {
        clearTimeout(timer);
        sock.destroy();
        next(e);
      });
    };
    next();
  });
}

// vet(host) -> Promise<{ ok, addrs, reason }> ; onBlocked({ url, reason, key }) avant toute réponse.
export async function startProxy({ vet, onBlocked }) {
  const sockets = new Set();
  const track = (s) => {
    sockets.add(s);
    s.setTimeout(IDLE_TIMEOUT_MS, () => s.destroy());
    s.on('close', () => sockets.delete(s));
    s.on('error', () => s.destroy());
  };

  const refuse = (url, reason, key) => {
    try {
      onBlocked({ url, reason, key });
    } catch {
      // le rapport ne doit jamais ouvrir la connexion
    }
  };

  // Requête en clair (forme absolue « GET http://hôte/chemin »).
  const server = http.createServer((req, res) => {
    plain(req, res).catch(() => {
      if (!res.headersSent) res.writeHead(502, { 'content-type': 'text/plain' }).end('proxy error');
      else res.destroy();
    });
  });

  async function plain(req, res) {
    let url;
    try {
      url = new URL(req.url);
    } catch {
      res.writeHead(400, { 'content-type': 'text/plain' }).end('absolute URL required');
      return;
    }
    if (url.protocol !== 'http:') {
      res.writeHead(400, { 'content-type': 'text/plain' }).end('only http is proxied in clear');
      return;
    }
    const host = url.hostname.toLowerCase().replace(/^\[|\]$/g, '');
    const port = Number(url.port || 80);
    const key = originKey(host, port);
    let verdict;
    try {
      verdict = await vet(host);
    } catch {
      verdict = { ok: false, addrs: [], reason: 'unresolved' };
    }
    if (!verdict.ok) {
      refuse(url.href, verdict.reason, key);
      res.writeHead(403, { 'content-type': 'text/plain', [BLOCKED_HEADER]: verdict.reason }).end('blocked by the network filter');
      return;
    }
    let upstream;
    try {
      upstream = await connectAny(verdict.addrs, port);
    } catch {
      if (!res.headersSent) res.writeHead(502, { 'content-type': 'text/plain' }).end('upstream connection failed');
      return;
    }
    track(upstream);
    const headers = []; // forme brute à plat : noms et casse conservés
    for (let i = 0; i < req.rawHeaders.length; i += 2) {
      const name = req.rawHeaders[i];
      if (HOP_HEADERS.has(name.toLowerCase())) continue;
      headers.push(name, req.rawHeaders[i + 1]);
    }
    const out = http.request({
      method: req.method,
      path: url.pathname + url.search,
      headers,
      setHost: false,
      // La socket déjà ouverte vers l'adresse vérifiée : aucune résolution ici.
      // Pas d'`agent` : avec createConnection, Node n'utilise alors ni agent ni
      // pool (`agent: false` créerait un agent qui ignore createConnection).
      createConnection: () => upstream,
    });
    out.on('response', (up) => {
      const h = [];
      for (let i = 0; i < up.rawHeaders.length; i += 2) {
        const name = up.rawHeaders[i];
        if (HOP_HEADERS.has(name.toLowerCase())) continue;
        h.push(name, up.rawHeaders[i + 1]);
      }
      res.writeHead(up.statusCode ?? 502, h);
      up.pipe(res);
    });
    out.on('error', () => {
      if (!res.headersSent) res.writeHead(502, { 'content-type': 'text/plain' }).end('upstream error');
      else res.destroy();
    });
    req.pipe(out);
  }

  server.on('connection', track);

  // Tunnel (HTTPS, WebSocket) : on vérifie l'hôte puis on relie les deux sockets.
  server.on('connect', (req, client, head) => tunnel(req, client, head).catch(() => client.destroy()));

  async function tunnel(req, client, head) {
    track(client);
    const target = splitHostPort(req.url ?? '');
    if (!target) {
      client.end('HTTP/1.1 400 Bad Request\r\ncontent-length: 0\r\n\r\n');
      return;
    }
    const key = originKey(target.host, target.port);
    let verdict;
    try {
      verdict = await vet(target.host);
    } catch {
      verdict = { ok: false, addrs: [], reason: 'unresolved' };
    }
    const shown = net.isIP(target.host) === 6 ? `[${target.host}]` : target.host;
    if (!verdict.ok) {
      refuse(`https://${shown}${target.port === 443 ? '' : `:${target.port}`}/`, verdict.reason, key);
      client.end(`HTTP/1.1 403 Forbidden\r\n${BLOCKED_HEADER}: ${verdict.reason}\r\ncontent-length: 0\r\n\r\n`);
      return;
    }
    let upstream;
    try {
      upstream = await connectAny(verdict.addrs, target.port);
    } catch {
      client.end('HTTP/1.1 502 Bad Gateway\r\ncontent-length: 0\r\n\r\n');
      return;
    }
    track(upstream);
    client.write('HTTP/1.1 200 Connection Established\r\n\r\n');
    if (head?.length) upstream.write(head);
    upstream.pipe(client);
    client.pipe(upstream);
    upstream.on('close', () => client.destroy());
    client.on('close', () => upstream.destroy());
  }

  // Mise à niveau en clair (WebSocket sans tunnel) : Chromium passe par CONNECT, on refuse le reste.
  server.on('upgrade', (req, socket) => {
    track(socket);
    socket.end('HTTP/1.1 400 Bad Request\r\ncontent-length: 0\r\n\r\n');
  });

  server.on('clientError', (_e, socket) => socket.destroy());

  await new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(0, '127.0.0.1', resolve);
  });
  const { port } = server.address();
  return {
    port,
    url: `http://127.0.0.1:${port}`,
    close: async () => {
      for (const s of sockets) s.destroy();
      await new Promise((r) => server.close(() => r()));
    },
  };
}
