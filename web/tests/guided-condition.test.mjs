// The guided rule editor's draft: text fields in, the server's condition out.
// Run: npm test
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { conditionFrom, draftFrom, newDraft, newRow } from '../src/lib/components/alerts/rules/guided.ts';

test('a single threshold row is a plain condition with its hold in seconds', () => {
	const draft = newDraft();
	draft.rows[0].metric = ' dumbmonit_cpu_usage_percent ';
	draft.rows[0].value = '90';
	assert.deepEqual(conditionFrom(draft), {
		condition: { type: 'threshold', metric: 'dumbmonit_cpu_usage_percent', operator: '>', value: 90, for_secs: 300 }
	});
});

test('several rows are joined by the chosen combinator', () => {
	const draft = newDraft();
	draft.rows[0].metric = 'a';
	draft.rows[0].value = '1';
	const silent = newRow('no_data');
	silent.metric = 'b';
	silent.windowText = '2';
	silent.windowUnit = 'h';
	draft.rows.push(silent);
	draft.join = 'any';
	const built = conditionFrom(draft);
	assert.equal(built.condition.type, 'any');
	assert.deepEqual(built.condition.conditions[1], { type: 'no_data', metric: 'b', window_secs: 7200 });
});

test('the first invalid row is named', () => {
	const draft = newDraft();
	assert.deepEqual(conditionFrom(draft), { problem: 'metric', row: 0 });
	draft.rows[0].metric = 'a';
	assert.deepEqual(conditionFrom(draft), { problem: 'value', row: 0 });
	draft.rows[0].value = '1';
	const count = newRow('count');
	count.metric = 'b';
	count.value = '0';
	count.times = '0';
	draft.rows.push(count);
	assert.deepEqual(conditionFrom(draft), { problem: 'times', row: 1 });
	count.times = '3';
	count.windowText = '30';
	count.windowUnit = 's';
	assert.deepEqual(conditionFrom(draft), { problem: 'window', row: 1 });
});

test('a window shorter than a minute is refused', () => {
	const row = newRow('changed');
	row.metric = 'version';
	row.windowText = '30';
	row.windowUnit = 's';
	assert.deepEqual(conditionFrom({ join: 'all', rows: [row] }), { problem: 'window', row: 0 });
	row.windowText = '1';
	row.windowUnit = 'h';
	assert.deepEqual(conditionFrom({ join: 'all', rows: [row] }), {
		condition: { type: 'changed', metric: 'version', window_secs: 3600, min_changes: 1 }
	});
});

test('a stored condition comes back as the same draft, and a nested one does not', () => {
	const stored = {
		type: 'all',
		conditions: [
			{ type: 'threshold', metric: 'a', operator: '<=', value: 5.5, for_secs: 7200 },
			{ type: 'count', metric: 'b', operator: '>', value: 0, window_secs: 1800, min_count: 3 }
		]
	};
	const draft = draftFrom(stored);
	assert.equal(draft.join, 'all');
	assert.equal(draft.rows[0].holdText, '2');
	assert.equal(draft.rows[0].holdUnit, 'h');
	assert.equal(draft.rows[1].windowText, '30');
	assert.deepEqual(conditionFrom(draft), { condition: stored });
	assert.equal(draftFrom({ type: 'all', conditions: [stored, stored] }), null);
	assert.equal(draftFrom(null), null);
});
