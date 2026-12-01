/**
 * What a widget needs to be shown and edited: sizes and defaults per kind,
 * threshold levels, number formatting, and the JSON file a dashboard is
 * exported to and imported from. Pure (type imports only), so the tests run
 * it with plain Node.
 */
import type { DashboardPayload, DashboardWidget, OverviewKind, WidgetKind } from '../api/dashboards';

/** The panels of the Overview, in the order the editor offers them. */
export const OVERVIEW_KINDS: readonly OverviewKind[] = ['status_line', 'figures', 'problems', 'upcoming', 'sites', 'services', 'events'];

/** Every kind the server accepts (`crates/server/src/dashboards`). */
export const WIDGET_KINDS: readonly WidgetKind[] = ['chart', 'stat', 'group', 'top', 'map', ...OVERVIEW_KINDS];

/** Kinds set up in the widget editor; the others only take a title. */
export const SET_UP_KINDS: readonly WidgetKind[] = ['chart', 'stat', 'group', 'top'];

export function isOverviewKind(kind: string): kind is OverviewKind {
	return (OVERVIEW_KINDS as readonly string[]).includes(kind);
}

/**
 * Kinds whose rows run edge to edge, as on the Overview: no padding around
 * them, and no rule under the widget's header (their first row draws it).
 */
export function isFlush(kind: string): boolean {
	return isOverviewKind(kind) && kind !== 'status_line';
}

/** Size of a new widget, in grid cells. */
export const DEFAULT_SIZE: Record<WidgetKind, { w: number; h: number }> = {
	chart: { w: 6, h: 5 },
	stat: { w: 3, h: 3 },
	group: { w: 4, h: 5 },
	top: { w: 4, h: 5 },
	map: { w: 6, h: 7 },
	status_line: { w: 4, h: 2 },
	figures: { w: 12, h: 2 },
	problems: { w: 8, h: 7 },
	upcoming: { w: 4, h: 7 },
	sites: { w: 4, h: 6 },
	services: { w: 4, h: 6 },
	events: { w: 4, h: 6 }
};

/** Smallest a widget can be resized to: below that its content no longer reads. */
export const MIN_SIZE: Record<WidgetKind, { w: number; h: number }> = {
	chart: { w: 3, h: 3 },
	stat: { w: 2, h: 2 },
	group: { w: 3, h: 3 },
	top: { w: 3, h: 3 },
	map: { w: 4, h: 4 },
	status_line: { w: 3, h: 2 },
	figures: { w: 4, h: 2 },
	problems: { w: 4, h: 4 },
	upcoming: { w: 3, h: 4 },
	sites: { w: 3, h: 4 },
	services: { w: 3, h: 4 },
	events: { w: 3, h: 4 }
};

/** Where an Overview panel's title leads, as on the Overview (the page with the whole list). */
export const OVERVIEW_LINKS: Partial<Record<WidgetKind, string>> = {
	problems: '/alerts',
	sites: '/targets',
	services: '/targets',
	events: '/alerts?tab=history'
};

/** Same limits as the server (`crates/server/src/dashboards`). */
export const MAX_WIDGETS = 40;
export const MAX_SERIES = 4;
export const MAX_TOP = 20;
export const MAX_NAME = 80;

/** Time ranges offered, in seconds; the server accepts these only. */
export const RANGES = [900, 3600, 21600, 86400, 604800, 2592000] as const;

/** Dashboards redraw on their own this often while the tab is visible. */
export const REFRESH_MS = 60_000;

export function defaultConfig(kind: WidgetKind): Record<string, unknown> {
	switch (kind) {
		case 'chart':
			return { series: [{ query: '', label: '' }], unit: '' };
		case 'stat':
			return { query: '', unit: '', direction: 'above' };
		case 'group':
			return { folder: '' };
		case 'top':
			return { query: '', unit: '', limit: 5, order: 'desc' };
		default:
			return {};
	}
}

/** A random-enough id that the server accepts (`[A-Za-z0-9_-]{1,40}`). */
export function newWidgetId(taken: readonly string[]): string {
	for (;;) {
		const id = `w${Math.random().toString(36).slice(2, 10)}`;
		if (!taken.includes(id)) return id;
	}
}

export function cfgString(widget: DashboardWidget, key: string): string {
	const value = widget.config[key];
	return typeof value === 'string' ? value : '';
}

export function cfgNumber(widget: DashboardWidget, key: string): number | undefined {
	const value = widget.config[key];
	return typeof value === 'number' && Number.isFinite(value) ? value : undefined;
}

export function cfgSeries(widget: DashboardWidget): { query: string; label: string }[] {
	const raw = widget.config.series;
	if (!Array.isArray(raw)) return [];
	return raw
		.filter((item): item is Record<string, unknown> => typeof item === 'object' && item !== null)
		.map((item) => ({
			query: typeof item.query === 'string' ? item.query : '',
			label: typeof item.label === 'string' ? item.label : ''
		}));
}

export type StatLevel = 'none' | 'ok' | 'warn' | 'crit';

/** Where a value stands against its thresholds. `below`: a low value is the bad one. */
export function statLevel(
	value: number | null,
	warn: number | undefined,
	crit: number | undefined,
	direction: 'above' | 'below'
): StatLevel {
	if (value === null || (warn === undefined && crit === undefined)) return 'none';
	const past = (limit: number | undefined) =>
		limit !== undefined && (direction === 'below' ? value <= limit : value >= limit);
	if (past(crit)) return 'crit';
	if (past(warn)) return 'warn';
	return 'ok';
}

/** Short figure for a big or long value: 1234567 becomes "1.23M", 0.123456 "0.123". */
export function formatValue(value: number): string {
	const abs = Math.abs(value);
	if (abs >= 1e9) return `${+(value / 1e9).toPrecision(3)}G`;
	if (abs >= 1e6) return `${+(value / 1e6).toPrecision(3)}M`;
	if (abs >= 1e4) return `${+(value / 1e3).toPrecision(3)}k`;
	if (Number.isInteger(value)) return String(value);
	return String(+value.toPrecision(abs >= 100 ? 4 : 3));
}

/** About 300 points per chart, like the device pages. */
export function stepFor(seconds: number): number {
	return Math.max(10, Math.round(seconds / 300));
}

/** The MetricsQL of a top N: `topk` or `bottomk` around the widget's query. */
export function topQuery(query: string, limit: number, order: 'desc' | 'asc'): string {
	return `${order === 'asc' ? 'bottomk' : 'topk'}(${limit}, ${query})`;
}

/** Whether a monitor in `folder` belongs to the widget's folder (subfolders included; empty: all). */
export function inFolder(folder: string, chosen: string): boolean {
	if (chosen === '') return true;
	return folder === chosen || folder.startsWith(`${chosen}/`);
}

/** A name not yet used among `taken` (case-insensitive): "Ops", then "Ops (2)", "Ops (3)"… */
export function freeName(name: string, taken: readonly string[]): string {
	const used = new Set(taken.map((n) => n.toLowerCase()));
	const base = name.trim().slice(0, MAX_NAME) || 'Dashboard';
	if (!used.has(base.toLowerCase())) return base;
	for (let i = 2; ; i += 1) {
		const suffix = ` (${i})`;
		const candidate = `${base.slice(0, MAX_NAME - suffix.length)}${suffix}`;
		if (!used.has(candidate.toLowerCase())) return candidate;
	}
}

export const EXPORT_FORMAT = 'dumbmonit.dashboard';

/** The exported file: the dashboard without its owner, id or sharing. */
export function exportFile(dashboard: { name: string; range_secs: number; widgets: DashboardWidget[] }): string {
	const file = {
		format: EXPORT_FORMAT,
		version: 1,
		name: dashboard.name,
		range_secs: dashboard.range_secs,
		widgets: dashboard.widgets.map(({ id, type, title, x, y, w, h, config }) => ({ id, type, title, x, y, w, h, config }))
	};
	return `${JSON.stringify(file, null, 2)}\n`;
}

/** A file name for the export: letters, digits and dashes. */
export function exportFileName(name: string): string {
	const slug = name
		.toLowerCase()
		.normalize('NFKD')
		.replace(/[^a-z0-9]+/g, '-')
		.replace(/^-+|-+$/g, '');
	return `dashboard-${slug || 'export'}.json`;
}

/**
 * Reads an exported file into what `POST /dashboards` takes. Never shared on
 * import. `null` when the text is not a dashboard file; the server checks
 * every widget again.
 */
export function parseImport(text: string): DashboardPayload | null {
	let raw: unknown;
	try {
		raw = JSON.parse(text);
	} catch {
		return null;
	}
	if (typeof raw !== 'object' || raw === null || Array.isArray(raw)) return null;
	const file = raw as Record<string, unknown>;
	if (file.format !== undefined && file.format !== EXPORT_FORMAT) return null;
	if (typeof file.name !== 'string' || !Array.isArray(file.widgets)) return null;
	const range = typeof file.range_secs === 'number' && (RANGES as readonly number[]).includes(file.range_secs) ? file.range_secs : 3600;
	const widgets = file.widgets.filter(
		(item): item is DashboardWidget =>
			typeof item === 'object' &&
			item !== null &&
			typeof (item as DashboardWidget).id === 'string' &&
			(WIDGET_KINDS as readonly string[]).includes((item as DashboardWidget).type)
	);
	return {
		name: file.name,
		shared: false,
		range_secs: range,
		widgets: widgets.map((w) => ({ ...w, title: typeof w.title === 'string' ? w.title : '', config: typeof w.config === 'object' && w.config !== null ? w.config : {} }))
	};
}
