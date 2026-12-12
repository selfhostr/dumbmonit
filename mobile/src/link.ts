/**
 * Links the app understands.
 *
 *  - pairing: `dumbmonit://pair?u=<base url>&c=<code>&p=<sha256//base64 pin, or empty>` (QR code or deep link);
 *  - opening an alert (notification payload `url`): `dumbmonit://alert/<fingerprint>?u=<base url>`.
 *
 * Pure functions, no React Native import: they run under the unit tests.
 */

export type PairLink = { baseUrl: string; code: string; pin: string | null };

export type PairParseError = 'not_a_link' | 'wrong_target' | 'bad_url' | 'no_code' | 'bad_pin';

export type PairParse = { ok: true; link: PairLink } | { ok: false; error: PairParseError };

export const PIN_PREFIX = 'sha256//';

/**
 * A public key pin as the server writes it in the QR code and as the native
 * `pinnedFetch` expects it: `sha256//<base64 of the SHA-256 of the certificate's
 * SubjectPublicKeyInfo>`. Accepts the prefix or not, standard or URL-safe
 * base64, padding or not (and a `+` turned into a space by a pasted link);
 * returns the canonical `sha256//<standard base64>`, or null if not a pin.
 */
export function normalizePin(raw: string): string | null {
  let text = raw.trim();
  if (text.toLowerCase().startsWith(PIN_PREFIX)) text = text.slice(PIN_PREFIX.length);
  text = text.replace(/ /g, '+').replace(/-/g, '+').replace(/_/g, '/').replace(/=+$/, '');
  // 32 bytes = 43 base64 characters (the last one carries 2 padding bits, always zero).
  if (!/^[A-Za-z0-9+/]{42}[AEIMQUYcgkosw048]$/.test(text)) return null;
  return `${PIN_PREFIX}${text}=`;
}

/** `https://host:8443/` -> `https://host:8443`; null unless an http(s) URL without credentials. */
export function normalizeBaseUrl(raw: string): string | null {
  const text = raw.trim();
  const match = /^(https?):\/\/([^/?#\s]+)(\/[^?#\s]*)?$/i.exec(text);
  if (!match) return null;
  const authority = match[2];
  if (authority.includes('@')) return null;
  const path = (match[3] ?? '').replace(/\/+$/, '');
  return `${match[1].toLowerCase()}://${authority}${path}`;
}

/** True for a plain `http://` address: the app says "unencrypted" next to it. */
export function isUnencrypted(baseUrl: string): boolean {
  return baseUrl.toLowerCase().startsWith('http://');
}

function parseQuery(query: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const part of query.split('&')) {
    if (!part) continue;
    const eq = part.indexOf('=');
    const key = eq < 0 ? part : part.slice(0, eq);
    const value = eq < 0 ? '' : part.slice(eq + 1);
    try {
      out[decodeURIComponent(key.replace(/\+/g, ' '))] = decodeURIComponent(value.replace(/\+/g, ' '));
    } catch {
      out[key] = value;
    }
  }
  return out;
}

/** Splits `dumbmonit://host/path?query` without relying on a `URL` that Hermes only half implements. */
function splitAppLink(link: string): { host: string; path: string; query: Record<string, string> } | null {
  const match = /^dumbmonit:\/\/([^/?#]*)([^?#]*)(?:\?([^#]*))?/i.exec(link.trim());
  if (!match) return null;
  return { host: match[1].toLowerCase(), path: match[2] ?? '', query: parseQuery(match[3] ?? '') };
}

/** Reads a pairing link (QR content, deep link, or what the user pasted). */
export function parsePairLink(input: string): PairParse {
  const parts = splitAppLink(input);
  if (!parts) return { ok: false, error: 'not_a_link' };
  if (parts.host !== 'pair' && parts.path.replace(/^\//, '') !== 'pair') return { ok: false, error: 'wrong_target' };
  const baseUrl = normalizeBaseUrl(parts.query.u ?? '');
  if (!baseUrl) return { ok: false, error: 'bad_url' };
  const code = (parts.query.c ?? '').trim();
  if (!code) return { ok: false, error: 'no_code' };
  let pin: string | null = null;
  if (parts.query.p !== undefined && parts.query.p !== '') {
    pin = normalizePin(parts.query.p);
    if (!pin) return { ok: false, error: 'bad_pin' };
  }
  return { ok: true, link: { baseUrl, code, pin } };
}

/** What a notification tap asks for: an alert, on a given server when the link names one. */
export type OpenAlertLink = { fingerprint: string; baseUrl: string | null };

export function parseOpenAlertLink(input: string): OpenAlertLink | null {
  const parts = splitAppLink(input);
  if (!parts || parts.host !== 'alert') return null;
  let fingerprint = parts.path.replace(/^\//, '');
  try {
    fingerprint = decodeURIComponent(fingerprint);
  } catch {
    /* keep it raw */
  }
  if (!fingerprint) return null;
  const baseUrl = parts.query.u ? normalizeBaseUrl(parts.query.u) : null;
  return { fingerprint, baseUrl };
}

/** Builds a pairing link (used by tests and by "paste a link" examples). */
export function buildPairLink(link: PairLink): string {
  const pin = link.pin ? `&p=${encodeURIComponent(link.pin)}` : '';
  return `dumbmonit://pair?u=${encodeURIComponent(link.baseUrl)}&c=${encodeURIComponent(link.code)}${pin}`;
}
