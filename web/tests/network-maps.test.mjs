// Drawn network maps: plan arithmetic, placement of new devices, one line per pair. Run: npm test
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { fitToPlan, freeSpots, moved, oneLinkPerPair, planSize, straightLink, toFraction, toPoint } from '../src/lib/components/netmap/model.ts';

test('the drawing space keeps the long side and the ratio of the plan', () => {
	assert.deepEqual(planSize(1600, 900), { width: 1200, height: 675 });
	assert.deepEqual(planSize(3000, 6000), { width: 600, height: 1200 });
	// A broken size falls back to 16:9 instead of dividing by zero.
	assert.deepEqual(planSize(0, 0), { width: 1200, height: 675 });
});

test('a point and its fraction round-trip, kept off the edge', () => {
	const plan = planSize(1600, 900);
	const point = toPoint({ x: 0.25, y: 0.5 }, plan);
	assert.deepEqual(point, { x: 300, y: 337.5 });
	assert.deepEqual(toFraction(point, plan), { x: 0.25, y: 0.5 });
	assert.deepEqual(toFraction({ x: -50, y: 9999 }, plan), { x: 0.02, y: 0.98 });
});

test('laid out points are fitted into the plan with a margin, proportions kept', () => {
	const plan = { width: 1200, height: 600 };
	const placed = fitToPlan(
		[
			{ id: 't1', x: 0, y: 0 },
			{ id: 't2', x: 400, y: 0 },
			{ id: 't3', x: 400, y: 200 }
		],
		plan
	);
	assert.equal(placed.length, 3);
	for (const p of placed) {
		assert.ok(p.x >= 0.02 && p.x <= 0.98 && p.y >= 0.02 && p.y <= 0.98, JSON.stringify(p));
	}
	// 400 x 200 scaled by the tighter axis (width): the ratio of the layout survives.
	const [a, b, c] = placed;
	assert.ok(Math.abs((b.x - a.x) * plan.width - 2 * (c.y - b.y) * plan.height) < 2);
	assert.deepEqual(fitToPlan([], plan), []);
	// One node alone sits in the middle.
	assert.deepEqual(fitToPlan([{ id: 't9', x: 50, y: 70 }], plan), [{ node: 't9', x: 0.5, y: 0.5 }]);
});

test('new devices fall on free spots, never on a placed one', () => {
	const first = freeSpots([], 3);
	assert.equal(first.length, 3);
	assert.deepEqual(freeSpots([], 3), first, 'deterministic');
	const taken = [first[0]];
	const next = freeSpots(taken, 3);
	assert.equal(next.length, 3);
	for (const spot of next) {
		assert.ok(Math.abs(spot.x - first[0].x) >= 0.06 || Math.abs(spot.y - first[0].y) >= 0.04, JSON.stringify(spot));
	}
	// Two new devices never share a spot.
	const keys = new Set(next.map((s) => `${s.x}|${s.y}`));
	assert.equal(keys.size, 3);
	// A full plan still places everything inside it.
	for (const spot of freeSpots([], 400)) assert.ok(spot.x <= 1 && spot.y <= 1);
});

test('a pair of devices gets one line: traffic first, then cabling', () => {
	const edges = [
		{ from: 't1', to: 't2', source: 'parent', traffic: null },
		{ from: 't2', to: 't1', source: 'lldp', traffic: null },
		{ from: 't1', to: 't3', source: 'lldp', traffic: null },
		{ from: 't3', to: 't1', source: 'l2', traffic: { measured_on: 't3' } },
		{ from: 't4', to: 't4', source: 'manual', traffic: null }
	];
	const kept = oneLinkPerPair(edges);
	assert.equal(kept.length, 2);
	assert.equal(kept.find((e) => [e.from, e.to].includes('t2')).source, 'lldp');
	assert.equal(kept.find((e) => [e.from, e.to].includes('t3')).source, 'l2');
});

test('moving a device changes only that one', () => {
	const placed = [
		{ node: 't1', x: 0.1, y: 0.1 },
		{ node: 't2', x: 0.5, y: 0.5 }
	];
	const after = moved(placed, 't2', { x: 0.9, y: 0.8 });
	assert.deepEqual(after[0], placed[0]);
	assert.deepEqual(after[1], { node: 't2', x: 0.9, y: 0.8 });
	assert.deepEqual(placed[1], { node: 't2', x: 0.5, y: 0.5 }, 'the original is untouched');
});

test('a link is trimmed at the rims of its two circles', () => {
	const link = straightLink({ x: 0, y: 0 }, { x: 100, y: 0 }, 20);
	assert.equal(link.path, 'M20,0 L80,0');
	assert.deepEqual(link.mid, { x: 50, y: 0 });
	assert.equal(straightLink({ x: 0, y: 0 }, { x: 30, y: 0 }, 20), null, 'overlapping circles draw no line');
});
