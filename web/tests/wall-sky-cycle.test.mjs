// The dark wall's sky loop: dusk, night, dawn, golden hour every 25 minutes. Run: npm test
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { cyclePhaseAt, mixHex } from '../src/lib/components/wall/paris/daylight.ts';

const MIN = 60_000;

test('the loop runs dusk, night, dawn, golden, then dusk again', () => {
	const at = (min) => cyclePhaseAt(new Date(min * MIN)).phase;
	assert.deepEqual([0, 7, 13, 19, 25].map(at), ['dusk', 'night', 'dawn', 'golden', 'dusk']);
});

test('it never shows the bright day', () => {
	for (let m = 0; m < 200; m++) assert.notEqual(cyclePhaseAt(new Date(m * MIN)).phase, 'day');
});

test('it moves smoothly: t grows inside a phase and the next one follows', () => {
	const a = cyclePhaseAt(new Date(0));
	const b = cyclePhaseAt(new Date(3 * MIN));
	assert.equal(a.t, 0);
	assert.ok(b.t > 0.4 && b.t < 0.6);
	assert.equal(b.next, 'night');
	assert.equal(cyclePhaseAt(new Date(24 * MIN)).next, 'dusk');
});

test('every screen reads the same sky, whatever the period offset', () => {
	assert.deepEqual(cyclePhaseAt(new Date(5 * 25 * MIN + 9 * MIN)), cyclePhaseAt(new Date(9 * MIN)));
	assert.equal(cyclePhaseAt(new Date(-MIN)).phase, 'golden');
});

test('colours blend', () => {
	assert.equal(mixHex('#000000', '#ffffff', 0.5), '#808080');
	assert.equal(mixHex('#102030', '#102030', 0.7), '#102030');
	assert.equal(mixHex('#000000', '#ff0000', 2), '#ff0000');
});
