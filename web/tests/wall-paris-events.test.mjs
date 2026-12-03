// The Paris scene's calendar: sparkle, sleeping windows, moon phase, seasons, calm streak. Run: npm test
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
	isSparkleMinute,
	windowsAsleep,
	windowRatio,
	flipWindows,
	seasonOf,
	nextStreak,
	fireworksDue,
	parseStored
} from '../src/lib/components/wall/paris/events.ts';

test('the tower sparkles in the first five minutes of every hour', () => {
	assert.equal(isSparkleMinute(new Date(2026, 5, 1, 14, 0)), true);
	assert.equal(isSparkleMinute(new Date(2026, 5, 1, 14, 4)), true);
	assert.equal(isSparkleMinute(new Date(2026, 5, 1, 14, 5)), false);
});

test('the city sleeps from 01:00 to 06:00', () => {
	assert.equal(windowsAsleep(new Date(2026, 5, 1, 0, 59)), false);
	assert.equal(windowsAsleep(new Date(2026, 5, 1, 1, 0)), true);
	assert.equal(windowsAsleep(new Date(2026, 5, 1, 5, 59)), true);
	assert.equal(windowsAsleep(new Date(2026, 5, 1, 6, 0)), false);
	assert.ok(windowRatio(new Date(2026, 5, 1, 3, 0)) < windowRatio(new Date(2026, 5, 1, 21, 0)));
});

test('a few windows change at once, and only a few', () => {
	const lit = new Set([1, 2, 3]);
	const next = flipWindows(lit, 100, 1, 3, () => 0.5);
	assert.ok(next.has(50));
	assert.deepEqual([...lit], [1, 2, 3]);
	const off = flipWindows(new Set([50]), 100, 0, 1, () => 0.5);
	assert.equal(off.has(50), false);
});

test('Christmas and April Fool', () => {
	assert.equal(seasonOf(new Date(2026, 11, 24)), 'christmas');
	assert.equal(seasonOf(new Date(2026, 11, 26)), 'christmas');
	assert.equal(seasonOf(new Date(2026, 11, 27)), null);
	assert.equal(seasonOf(new Date(2026, 3, 1)), 'aprilfool');
	assert.equal(seasonOf(new Date(2026, 3, 2)), null);
});

test('a calm streak begins with the first green reading and ends with a problem', () => {
	assert.equal(nextStreak(null, 0, 1000), 1000);
	assert.equal(nextStreak(1000, 0, 5000), 1000);
	assert.equal(nextStreak(1000, 2, 5000), null);
});

test('the fireworks come once per streak, after 24 h', () => {
	const day = 24 * 3600_000;
	assert.equal(fireworksDue(1000, 1000 + day - 1, null), false);
	assert.equal(fireworksDue(1000, 1000 + day, null), true);
	assert.equal(fireworksDue(1000, 1000 + 2 * day, 1000), false);
	assert.equal(fireworksDue(1000, 1000 + 2 * day, 500), true);
	assert.equal(fireworksDue(null, 1e12, null), false);
});

test('stored numbers', () => {
	assert.equal(parseStored('1700000000000'), 1700000000000);
	assert.equal(parseStored('x'), null);
	assert.equal(parseStored(null), null);
});
