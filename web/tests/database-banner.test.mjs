// Database recommendation: reason codes and the dismissal key. Run: npm test
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { dismissKey, displayReasons, isKnownReason, reasonSet } from '../src/lib/components/settings/database.ts';

test('reasons are a sorted set', () => {
	assert.deepEqual(reasonSet(['monitors', 'ha', 'monitors']), ['ha', 'monitors']);
});

test('the dismissal key ignores order and duplicates', () => {
	assert.equal(dismissKey(['ha', 'monitors']), dismissKey(['monitors', 'ha', 'ha']));
});

test('a new reason gives a new key, so the banner shows again', () => {
	assert.notEqual(dismissKey(['monitors']), dismissKey(['monitors', 'sqlite_size']));
	assert.notEqual(dismissKey([]), dismissKey(['ha']));
});

test('known reasons come in display order, unknown codes are dropped', () => {
	assert.deepEqual(displayReasons(['ha', 'whatever', 'sqlite_size']), ['sqlite_size', 'ha']);
	assert.equal(isKnownReason('lock_contention'), true);
	assert.equal(isKnownReason('nope'), false);
});
