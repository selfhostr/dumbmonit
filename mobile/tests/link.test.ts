import { describe, expect, it } from 'vitest';
import { buildPairLink, isUnencrypted, normalizeBaseUrl, normalizePin, parseOpenAlertLink, parsePairLink } from '../src/link';

const PIN = 'ab'.repeat(32);

describe('parsePairLink', () => {
  it('reads a full pairing link', () => {
    const link = `dumbmonit://pair?u=${encodeURIComponent('https://mon.example.org:8443/')}&c=ABC123&p=${PIN}`;
    expect(parsePairLink(link)).toEqual({ ok: true, link: { baseUrl: 'https://mon.example.org:8443', code: 'ABC123', pin: PIN } });
  });

  it('accepts a link without a pin (public certificate or plain http)', () => {
    const result = parsePairLink('dumbmonit://pair?u=http%3A%2F%2F192.168.1.5%3A8080&c=xyz');
    expect(result).toEqual({ ok: true, link: { baseUrl: 'http://192.168.1.5:8080', code: 'xyz', pin: null } });
  });

  it('normalises a colon-separated, upper-case fingerprint', () => {
    const colon = PIN.toUpperCase().match(/../g)!.join(':');
    const result = parsePairLink(`dumbmonit://pair?u=https%3A%2F%2Fh&c=1&p=${encodeURIComponent(colon)}`);
    expect(result.ok && result.link.pin).toBe(PIN);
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
    expect(normalizePin(`sha256/${PIN}`)).toBe(PIN);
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
