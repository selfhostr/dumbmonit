import { describe, expect, it } from 'vitest';
import { buildPairLink, isUnencrypted, normalizeBaseUrl, normalizePin, parseOpenAlertLink, parsePairLink } from '../src/link';

// What the server writes in the QR code: `sha256//` + base64 of a 32-byte SPKI digest.
const PIN = 'sha256//+/+/+/+/+/+/+/+/+/+/+/+/+/+/+/+/+/+/+/+/+/8=';
const URL_SAFE = '-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_8';

describe('parsePairLink', () => {
  it('reads a full pairing link', () => {
    const link = `dumbmonit://pair?u=${encodeURIComponent('https://mon.example.org:8443/')}&c=ABC123&p=${encodeURIComponent(PIN)}`;
    expect(parsePairLink(link)).toEqual({ ok: true, link: { baseUrl: 'https://mon.example.org:8443', code: 'ABC123', pin: PIN } });
  });

  it('accepts a link without a pin (public certificate or plain http)', () => {
    const result = parsePairLink('dumbmonit://pair?u=http%3A%2F%2F192.168.1.5%3A8080&c=xyz');
    expect(result).toEqual({ ok: true, link: { baseUrl: 'http://192.168.1.5:8080', code: 'xyz', pin: null } });
  });

  it('reads an empty pin as none (trusted certificate: system trust store)', () => {
    const result = parsePairLink('dumbmonit://pair?u=https%3A%2F%2Fmon.example.org&c=xyz&p=');
    expect(result).toEqual({ ok: true, link: { baseUrl: 'https://mon.example.org', code: 'xyz', pin: null } });
  });

  it('normalises a URL-safe pin without prefix, and a pasted one whose + became a space', () => {
    const safe = parsePairLink(`dumbmonit://pair?u=https%3A%2F%2Fh&c=1&p=${URL_SAFE}`);
    expect(safe.ok && safe.link.pin).toBe(PIN);
    const pasted = parsePairLink(`dumbmonit://pair?u=https%3A%2F%2Fh&c=1&p=${PIN.replace(/\+/g, ' ')}`);
    expect(pasted.ok && pasted.link.pin).toBe(PIN);
  });

  it('rejects what is not a pairing link', () => {
    expect(parsePairLink('https://example.org')).toEqual({ ok: false, error: 'not_a_link' });
    expect(parsePairLink('dumbmonit://alert/abc')).toEqual({ ok: false, error: 'wrong_target' });
    expect(parsePairLink('dumbmonit://pair?u=ftp%3A%2F%2Fh&c=1')).toEqual({ ok: false, error: 'bad_url' });
    expect(parsePairLink('dumbmonit://pair?u=https%3A%2F%2Fuser%3Apw%40h&c=1')).toEqual({ ok: false, error: 'bad_url' });
    expect(parsePairLink('dumbmonit://pair?u=https%3A%2F%2Fh')).toEqual({ ok: false, error: 'no_code' });
    expect(parsePairLink('dumbmonit://pair?u=https%3A%2F%2Fh&c=1&p=zz')).toEqual({ ok: false, error: 'bad_pin' });
  });

  it('round-trips through buildPairLink', () => {
    const link = { baseUrl: 'https://a.b:9', code: 'c d', pin: PIN };
    expect(parsePairLink(buildPairLink(link))).toEqual({ ok: true, link });
  });
});

describe('helpers', () => {
  it('normalizeBaseUrl trims slashes and rejects junk', () => {
    expect(normalizeBaseUrl(' HTTPS://Host:1/base/ ')).toBe('https://Host:1/base');
    expect(normalizeBaseUrl('host')).toBeNull();
  });
  it('normalizePin', () => {
    expect(normalizePin(PIN)).toBe(PIN);
    expect(normalizePin(URL_SAFE)).toBe(PIN);
    expect(normalizePin('ab'.repeat(32))).toBeNull();
    expect(normalizePin('abc')).toBeNull();
  });
  it('isUnencrypted', () => {
    expect(isUnencrypted('http://x')).toBe(true);
    expect(isUnencrypted('https://x')).toBe(false);
  });
});

describe('parseOpenAlertLink', () => {
  it('reads the fingerprint and the server', () => {
    expect(parseOpenAlertLink('dumbmonit://alert/f%2F1?u=https%3A%2F%2Fh%3A1')).toEqual({ fingerprint: 'f/1', baseUrl: 'https://h:1' });
    expect(parseOpenAlertLink('dumbmonit://alert/abc')).toEqual({ fingerprint: 'abc', baseUrl: null });
    expect(parseOpenAlertLink('dumbmonit://pair?u=x')).toBeNull();
  });
});
