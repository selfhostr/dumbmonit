// Settings → Mobile app: pairing address and countdown helpers. Run: npm test
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { clock, pairingBaseUrl, secondsLeft } from '../src/lib/mobile-app.ts';

test('the pairing address is the origin plus the base path, without a trailing slash', () => {
	assert.equal(pairingBaseUrl('https://nas.lan:8080', ''), 'https://nas.lan:8080');
	assert.equal(pairingBaseUrl('https://nas.lan:8080/', '/'), 'https://nas.lan:8080');
	assert.equal(pairingBaseUrl('https://example.org', '/dm'), 'https://example.org/dm');
	assert.equal(pairingBaseUrl('https://example.org', '/dm/'), 'https://example.org/dm');
	assert.equal(pairingBaseUrl('https://example.org', 'dm'), 'https://example.org/dm');
});

test('the countdown never goes below zero and rounds up', () => {
	const issued = 1_000_000;
	assert.equal(secondsLeft(issued, 120, issued), 120);
	assert.equal(secondsLeft(issued, 120, issued + 500), 120);
	assert.equal(secondsLeft(issued, 120, issued + 1_000), 119);
	assert.equal(secondsLeft(issued, 120, issued + 120_000), 0);
	assert.equal(secondsLeft(issued, 120, issued + 999_000), 0);
});

test('the clock shows minutes and seconds', () => {
	assert.equal(clock(120), '2:00');
	assert.equal(clock(105), '1:45');
	assert.equal(clock(9), '0:09');
	assert.equal(clock(0), '0:00');
	assert.equal(clock(-3), '0:00');
});
