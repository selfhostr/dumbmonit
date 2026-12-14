// Database recommendation: reason codes and the dismissal key. Run: npm test
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { dismissKey, displayReasons, isKnownReason, reasonSet } from '../src/lib/components/settings/database.ts';

test('reasons are a sorted set', () => {
	assert.deepEqual(reasonSet(['monitor_count', 'lock_contention', 'monitor_count']), ['lock_contention', 'monitor_count']);
});

test('the dismissal key ignores order and duplicates', () => {
	assert.equal(dismissKey(['lock_contention', 'monitor_count']), dismissKey(['monitor_count', 'lock_contention', 'lock_contention']));
});

test('a new reason gives a new key, so the banner shows again', () => {
	assert.notEqual(dismissKey(['monitor_count']), dismissKey(['monitor_count', 'database_size']));
	assert.notEqual(dismissKey([]), dismissKey(['lock_contention']));
});

test('known reasons come in display order, unknown codes are dropped', () => {
	assert.deepEqual(displayReasons(['lock_contention', 'whatever', 'database_size']), ['database_size', 'lock_contention']);
	assert.equal(isKnownReason('lock_contention'), true);
	assert.equal(isKnownReason('nope'), false);
});
