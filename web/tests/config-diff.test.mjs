// Configuration diff helpers. Run: npm test
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { skipLabel, wordDiff, pairWords } from '../src/lib/components/devices/netconfig/diff.ts';

test('skipLabel pluralises and defaults a null count to zero', () => {
	assert.equal(skipLabel(1), '⋯ 1 unchanged line');
	assert.equal(skipLabel(42), '⋯ 42 unchanged lines');
	assert.equal(skipLabel(null), '⋯ 0 unchanged lines');
});

test('wordDiff marks only the words that differ', () => {
	const { before, after } = wordDiff('Tarif : 10 € par mois', 'Tarif : 12 € par an');
	const changed = (segs) => segs.filter((s) => s.changed).map((s) => s.text);
	assert.deepEqual(changed(before), ['10', 'mois']);
	assert.deepEqual(changed(after), ['12', 'an']);
	assert.equal(before.map((s) => s.text).join(''), 'Tarif : 10 € par mois', 'the text joins back');
	const phrase = wordDiff('a b c d', 'a x y d');
	assert.deepEqual(changed(phrase.after), ['x y'], 'a replaced phrase is one run');
	const same = wordDiff('pareil', 'pareil');
	assert.deepEqual(same.after, [{ text: 'pareil', changed: false }]);
});

test('pairWords pairs deleted and inserted runs line by line', () => {
	const rows = pairWords([
		{ op: 'equal', text: 'Titre', count: null },
		{ op: 'delete', text: 'Prix 10', count: null },
		{ op: 'delete', text: 'Seul', count: null },
		{ op: 'insert', text: 'Prix 12', count: null },
		{ op: 'skip', text: '', count: 4 }
	]);
	assert.deepEqual(rows[0].segments, [{ text: 'Titre', changed: false }]);
	assert.deepEqual(rows[1].segments.filter((s) => s.changed).map((s) => s.text), ['10']);
	assert.deepEqual(rows[2].segments, [{ text: 'Seul', changed: false }], 'unpaired: whole');
	assert.deepEqual(rows[3].segments.filter((s) => s.changed).map((s) => s.text), ['12']);
	assert.equal(rows[4].count, 4);
});

test('wordDiff only compares what lies between the common head and tail', () => {
	const words = Array.from({ length: 3000 }, (_, i) => `w${i}`);
	const edited = [...words.slice(0, 1500), 'X', ...words.slice(1501)];
	const { before, after } = wordDiff(words.join(' '), edited.join(' '));
	assert.deepEqual(before.filter((s) => s.changed).map((s) => s.text), ['w1500']);
	assert.deepEqual(after.filter((s) => s.changed).map((s) => s.text), ['X']);
});

test('pairWords leaves pairs whole once the budget is spent', () => {
	const long = (tag) => Array.from({ length: 700 }, (_, i) => `${tag}${i}`).join(' ');
	const lines = [];
	for (let p = 0; p < 20; p++) lines.push({ op: 'delete', text: long('a'), count: null });
	for (let p = 0; p < 20; p++) lines.push({ op: 'insert', text: long('b'), count: null });
	const started = Date.now();
	const rows = pairWords(lines);
	assert.ok(Date.now() - started < 2000, 'stays fast');
	assert.ok(rows.some((r) => r.segments.length === 1 && !r.segments[0].changed), 'late pairs are whole');
});
