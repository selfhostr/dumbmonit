// The guided rule editor's draft: text fields in, the server's condition out.
// Run: npm test
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { conditionFrom, draftFrom, leafCount, newDraft, newGroup, newRow } from '../src/lib/components/alerts/rules/guided.ts';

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

test('a stored condition comes back as the same draft', () => {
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
	assert.equal(draftFrom(null), null);
});

test('a group inside the rule opens in the editor and comes back unchanged', () => {
	const stored = {
		type: 'all',
		conditions: [
			{ type: 'threshold', metric: 'disk_used_percent', operator: '>', value: 95, for_secs: 0 },
			{
				type: 'any',
				conditions: [
					{ type: 'threshold', metric: 'service_up', operator: '==', value: 0, for_secs: 0 },
					{ type: 'no_data', metric: 'service_up', window_secs: 600 }
				]
			}
		]
	};
	const draft = draftFrom(stored);
	assert.ok(draft, 'not sent to expert mode');
	assert.equal(draft.rows[1].type, 'group');
	assert.equal(draft.rows[1].join, 'any');
	assert.equal(draft.rows[1].rows.length, 2);
	assert.equal(leafCount(draft), 3);
	assert.deepEqual(conditionFrom(draft), { condition: stored });
});

test('only what the server cannot nest stays in expert mode', () => {
	const leaf = { type: 'threshold', metric: 'a', operator: '>', value: 1, for_secs: 0 };
	const group = { type: 'any', conditions: [leaf, leaf] };
	// Three levels: a group inside a group.
	assert.equal(draftFrom({ type: 'all', conditions: [leaf, { type: 'all', conditions: [group] }] }), null);
	// An empty group, or more than ten conditions once the groups are opened up.
	assert.equal(draftFrom({ type: 'all', conditions: [leaf, { type: 'any', conditions: [] }] }), null);
	const many = { type: 'any', conditions: Array.from({ length: 6 }, () => leaf) };
	assert.equal(draftFrom({ type: 'all', conditions: [many, many] }), null);
	assert.ok(draftFrom({ type: 'all', conditions: [many, leaf] }));
});

test('a new group joins the other way round, and its problems are numbered inside it', () => {
	const draft = newDraft();
	draft.rows[0].metric = 'a';
	draft.rows[0].value = '1';
	const group = newGroup(draft.join);
	assert.equal(group.join, 'any');
	assert.equal(group.rows.length, 2);
	draft.rows.push(group);
	group.rows[0].metric = 'b';
	group.rows[0].value = '2';
	assert.deepEqual(conditionFrom(draft), { problem: 'metric', row: 1, sub: 1 });
	group.rows[1].metric = 'c';
	group.rows[1].value = '3';
	group.rows[1].holdText = '0';
	const built = conditionFrom(draft);
	assert.equal(built.condition.type, 'all');
	assert.deepEqual(built.condition.conditions[1], {
		type: 'any',
		conditions: [
			{ type: 'threshold', metric: 'b', operator: '>', value: 2, for_secs: 300 },
			{ type: 'threshold', metric: 'c', operator: '>', value: 3, for_secs: 0 }
		]
	});
	group.rows = [];
	assert.deepEqual(conditionFrom(draft), { problem: 'empty', row: 1 });
});

test('a rule made of one group is that group', () => {
	const group = newGroup('all');
	for (const [index, row] of group.rows.entries()) {
		row.metric = `m${index}`;
		row.value = '1';
	}
	const built = conditionFrom({ join: 'all', rows: [group] });
	assert.equal(built.condition.type, 'any');
	assert.equal(built.condition.conditions.length, 2);
});
