// Database recommendation: reason codes and the dismissal key. Run: npm test
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { dismissKey, displayReasons, isKnownReason, reasonSet } from '../src/lib/components/settings/database.ts';

test('reasons are a sorted set', () => {
	assert.deepEqual(reasonSet(['monitor_count', 'high_availability', 'monitor_count']), ['high_availability', 'monitor_count']);
});

test('the dismissal key ignores order and duplicates', () => {
	assert.equal(dismissKey(['high_availability', 'monitor_count']), dismissKey(['monitor_count', 'high_availability', 'high_availability']));
});

test('a new reason gives a new key, so the banner shows again', () => {
	assert.notEqual(dismissKey(['monitor_count']), dismissKey(['monitor_count', 'database_size']));
	assert.notEqual(dismissKey([]), dismissKey(['high_availability']));
});

test('known reasons come in display order, unknown codes are dropped', () => {
	assert.deepEqual(displayReasons(['high_availability', 'whatever', 'database_size']), ['database_size', 'high_availability']);
	assert.equal(isKnownReason('lock_contention'), true);
	assert.equal(isKnownReason('nope'), false);
});
