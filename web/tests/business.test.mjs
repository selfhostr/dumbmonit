// Business services: tones, threshold clamp, form validity, loops. Run: npm test
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { clampMinOk, formValid, loopingIds, stateTone } from '../src/lib/business.ts';

test('every state has a tone, down is the warning plate', () => {
	assert.equal(stateTone('ok'), 'signal');
	assert.equal(stateTone('warning'), 'advisory');
	assert.equal(stateTone('down'), 'warning');
	assert.equal(stateTone('unknown'), 'ghost');
	assert.equal(stateTone('paused'), 'ghost');
});

test('the threshold only matters for at_least and stays within the components', () => {
	assert.equal(clampMinOk('all', 5, 3), 1);
	assert.equal(clampMinOk('worst', 0, 3), 1);
	assert.equal(clampMinOk('at_least', 5, 3), 3);
	assert.equal(clampMinOk('at_least', 0, 3), 1);
	assert.equal(clampMinOk('at_least', 2, 3), 2);
	assert.equal(clampMinOk('at_least', 2, 0), 1);
});

test('a form needs a name, a component and a fitting threshold', () => {
	assert.equal(formValid('Mail', 'all', 1, 2), true);
	assert.equal(formValid('  ', 'all', 1, 2), false);
	assert.equal(formValid('Mail', 'all', 1, 0), false);
	assert.equal(formValid('Mail', 'at_least', 3, 2), false);
	assert.equal(formValid('Mail', 'at_least', 2, 2), true);
});

test('a service cannot take itself or its ancestors as a component', () => {
	// 10 is contained by 20, which is contained by 30.
	const parents = new Map([
		[10, [20]],
		[20, [30]]
	]);
	assert.deepEqual([...loopingIds(10, parents)].sort(), [10, 20, 30]);
	assert.deepEqual([...loopingIds(null, parents)], []);
	assert.deepEqual([...loopingIds(99, parents)], [99]);
});
