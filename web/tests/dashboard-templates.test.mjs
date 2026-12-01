// Dashboard templates and the Overview's panels as widgets. Run: npm test
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { COLUMNS, MAX_HEIGHT, overlaps } from '../src/lib/dashboards/grid.ts';
import { TEMPLATE_IDS, TEMPLATE_RANGE, templateWidgets } from '../src/lib/dashboards/templates.ts';
import {
	DEFAULT_SIZE,
	MIN_SIZE,
	OVERVIEW_KINDS,
	RANGES,
	SET_UP_KINDS,
	WIDGET_KINDS,
	isFlush,
	isOverviewKind,
	parseImport,
	exportFile
} from '../src/lib/dashboards/widgets.ts';

const words = {
	cpu: 'CPU',
	memory: 'Memory',
	disk: 'Disks',
	traffic: 'Traffic',
	interfaces: 'Interfaces',
	errors: 'Errors',
	latency: 'Latency'
};

test('every kind the server knows has a size, and the Overview panels have no settings', () => {
	assert.deepEqual(
		[...WIDGET_KINDS].sort(),
		['chart', 'events', 'figures', 'group', 'map', 'problems', 'services', 'sites', 'stat', 'status_line', 'top', 'upcoming']
	);
	for (const kind of WIDGET_KINDS) {
		assert.ok(DEFAULT_SIZE[kind], kind);
		assert.ok(MIN_SIZE[kind].w <= DEFAULT_SIZE[kind].w && MIN_SIZE[kind].h <= DEFAULT_SIZE[kind].h, kind);
	}
	for (const kind of OVERVIEW_KINDS) {
		assert.ok(isOverviewKind(kind));
		assert.ok(!SET_UP_KINDS.includes(kind), kind);
	}
	assert.ok(!isOverviewKind('chart'));
	assert.ok(isFlush('problems'));
	assert.ok(!isFlush('status_line'), 'the status line keeps its padding');
	assert.ok(!isFlush('chart'));
});

test('each template fits the grid, without overlap or duplicate id, in kinds the server accepts', () => {
	for (const id of TEMPLATE_IDS) {
		const widgets = templateWidgets(id, words);
		assert.ok(widgets.length > 0, id);
		assert.ok(RANGES.includes(TEMPLATE_RANGE[id]), id);
		assert.equal(new Set(widgets.map((w) => w.id)).size, widgets.length, `${id}: duplicate id`);
		for (const w of widgets) {
			assert.ok(WIDGET_KINDS.includes(w.type), `${id}: ${w.type}`);
			assert.match(w.id, /^[A-Za-z0-9_-]{1,40}$/);
			assert.ok(w.x >= 0 && w.w >= MIN_SIZE[w.type].w && w.x + w.w <= COLUMNS, `${id}: ${w.id} width`);
			assert.ok(w.h >= MIN_SIZE[w.type].h && w.h <= MAX_HEIGHT, `${id}: ${w.id} height`);
			if (isOverviewKind(w.type)) {
				assert.deepEqual(w.config, {}, `${id}: ${w.id}`);
				assert.equal(w.title, '', 'an Overview panel keeps its own name, in each language');
			}
			if (w.type === 'chart') assert.ok(w.config.series.length === 1 && w.config.series[0].query, `${id}: ${w.id}`);
			if (w.type === 'top') assert.ok(w.config.query && w.config.limit === 5, `${id}: ${w.id}`);
		}
		for (const a of widgets) {
			for (const b of widgets) assert.ok(a === b || !overlaps(a, b), `${id}: ${a.id} overlaps ${b.id}`);
		}
	}
});

test('the Overview template holds the panels of the Overview page', () => {
	const kinds = templateWidgets('overview', words).map((w) => w.type);
	assert.deepEqual(kinds.sort(), ['events', 'figures', 'problems', 'services', 'sites', 'upcoming']);
});

test('titles come in translated, queries carry the metrics', () => {
	const servers = templateWidgets('servers', { ...words, cpu: 'Processeur' });
	const cpu = servers.find((w) => w.id === 'cpu');
	assert.equal(cpu.title, 'Processeur');
	assert.match(cpu.config.series[0].query, /dumbmonit_cpu_usage_percent/);
});

test('a dashboard made of Overview panels exports and imports as is', () => {
	const widgets = templateWidgets('overview', words);
	const back = parseImport(exportFile({ name: 'Home', range_secs: 86400, widgets }));
	assert.equal(back.widgets.length, widgets.length);
	assert.deepEqual(back.widgets.map((w) => w.type), widgets.map((w) => w.type));
});
