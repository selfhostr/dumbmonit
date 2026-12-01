/**
 * The guided rule editor's draft: a flat list of conditions joined by AND or OR,
 * edited as text fields and turned into the server's `GuidedCondition`.
 * Free of Svelte and of the message catalogue so it is testable with node.
 *
 * The server also accepts nested combinations (through the API); a rule that has
 * one is not editable here (`draftFrom` returns null) and stays in expert mode.
 */
import type { GuidedComparison, GuidedCondition } from '#lib/api/types.js';
import type { DurationUnit } from './units';

/** What a bound number field holds: its text, or a number once typed in, or null once emptied. */
export type Typed = string | number | null;
const asText = (typed: Typed): string => (typed === null ? '' : String(typed).trim());

// Kept local (no runtime import) so node can load this file on its own.
const UNIT_SECS: Record<DurationUnit, number> = { s: 1, m: 60, h: 3600, d: 86400 };
const HOLD_UNITS: DurationUnit[] = ['s', 'm', 'h', 'd'];

/** The largest unit `secs` is a whole number of, among `units`. */
function splitDuration(secs: number, units: DurationUnit[]): { value: number; unit: DurationUnit } {
	const ordered = [...units].sort((a, b) => UNIT_SECS[b] - UNIT_SECS[a]);
	for (const unit of ordered) {
		if (secs >= UNIT_SECS[unit] && secs % UNIT_SECS[unit] === 0) return { value: secs / UNIT_SECS[unit], unit };
	}
	const smallest = ordered[ordered.length - 1] ?? 's';
	return { value: Math.round(secs / UNIT_SECS[smallest]), unit: smallest };
}

/** Typed number and unit back to whole seconds; null when empty or not a number. */
function toSecs(text: Typed, unit: DurationUnit): number | null {
	if (asText(text) === '') return null;
	const value = Number(text);
	return Number.isFinite(value) ? Math.round(value * UNIT_SECS[unit]) : null;
}

export type RowType = 'threshold' | 'no_data' | 'changed' | 'count';
export type Join = 'all' | 'any';

export const ROW_TYPES: RowType[] = ['threshold', 'no_data', 'changed', 'count'];
export const COMPARISONS: GuidedComparison[] = ['>', '>=', '<', '<=', '==', '!='];
/** Units offered for a window: a window is one minute to fourteen days. */
export const WINDOW_UNITS: DurationUnit[] = ['m', 'h', 'd'];
/** Conditions a rule can combine (the server accepts ten). */
export const MAX_ROWS = 10;

export interface GuidedRow {
	/** Stable key for the list, not sent. */
	key: number;
	type: RowType;
	metric: string;
	operator: GuidedComparison;
	/** The compared value, as typed. */
	value: Typed;
	windowText: Typed;
	windowUnit: DurationUnit;
	/** How long a threshold must hold. */
	holdText: Typed;
	holdUnit: DurationUnit;
	/** Changes (`changed`) or occurrences (`count`) required. */
	times: Typed;
}

export interface GuidedDraft {
	join: Join;
	rows: GuidedRow[];
}

export type GuidedProblem = 'empty' | 'metric' | 'value' | 'window' | 'hold' | 'times';

let counter = 0;

export function newRow(type: RowType = 'threshold'): GuidedRow {
	counter += 1;
	return {
		key: counter,
		type,
		metric: '',
		operator: '>',
		value: '',
		windowText: '10',
		windowUnit: 'm',
		holdText: '5',
		holdUnit: 'm',
		times: type === 'count' ? '3' : '1'
	};
}

export function newDraft(): GuidedDraft {
	return { join: 'all', rows: [newRow()] };
}

function rowFrom(leaf: GuidedCondition): GuidedRow | null {
	if (leaf.type === 'all' || leaf.type === 'any') return null;
	const row = newRow(leaf.type);
	row.metric = leaf.metric;
	if (leaf.type === 'threshold' || leaf.type === 'count') {
		row.operator = leaf.operator;
		row.value = String(leaf.value);
	}
	if (leaf.type === 'threshold') {
		const hold = splitDuration(leaf.for_secs ?? 0, HOLD_UNITS);
		// No hold reads "0 minutes", not "0 days".
		row.holdText = String(hold.value);
		row.holdUnit = leaf.for_secs ? hold.unit : 'm';
	} else {
		const window = splitDuration(leaf.window_secs, WINDOW_UNITS);
		row.windowText = String(window.value);
		row.windowUnit = window.unit;
		if (leaf.type === 'changed') row.times = String(leaf.min_changes ?? 1);
		if (leaf.type === 'count') row.times = String(leaf.min_count);
	}
	return row;
}

/** The draft of a stored condition; null when it is not flat (expert only). */
export function draftFrom(condition: GuidedCondition | null | undefined): GuidedDraft | null {
	if (!condition) return null;
	const leaves = condition.type === 'all' || condition.type === 'any' ? condition.conditions : [condition];
	const rows = leaves.map(rowFrom);
	if (rows.length === 0 || rows.length > MAX_ROWS || rows.some((row) => row === null)) return null;
	return {
		join: condition.type === 'any' ? 'any' : 'all',
		rows: rows as GuidedRow[]
	};
}

function finite(text: Typed): number | null {
	const trimmed = asText(text);
	if (trimmed === '') return null;
	const value = Number(trimmed);
	return Number.isFinite(value) ? value : null;
}

function wholeCount(text: Typed): number | null {
	const value = finite(text);
	return value !== null && Number.isInteger(value) && value >= 1 && value <= 10_000 ? value : null;
}

function windowSecs(row: GuidedRow): number | null {
	const secs = toSecs(row.windowText, row.windowUnit);
	return secs !== null && secs >= 60 && secs <= 14 * 86_400 ? secs : null;
}

/** One row as a condition, or what is wrong with it. */
export function leafFrom(row: GuidedRow): GuidedCondition | GuidedProblem {
	const metric = row.metric.trim();
	if (metric === '') return 'metric';
	if (row.type === 'threshold') {
		const value = finite(row.value);
		if (value === null) return 'value';
		const hold = toSecs(row.holdText, row.holdUnit);
		if (hold === null || hold < 0 || hold > 7 * 86_400) return 'hold';
		return { type: 'threshold', metric, operator: row.operator, value, for_secs: hold };
	}
	const window = windowSecs(row);
	if (window === null) return 'window';
	if (row.type === 'no_data') return { type: 'no_data', metric, window_secs: window };
	const times = wholeCount(row.times);
	if (times === null) return 'times';
	if (row.type === 'changed') return { type: 'changed', metric, window_secs: window, min_changes: times };
	const value = finite(row.value);
	if (value === null) return 'value';
	return { type: 'count', metric, operator: row.operator, value, window_secs: window, min_count: times };
}

/** The draft as the server's condition, or the first problem with the row that has it. */
export function conditionFrom(draft: GuidedDraft): { condition: GuidedCondition } | { problem: GuidedProblem; row: number } {
	if (draft.rows.length === 0) return { problem: 'empty', row: -1 };
	const leaves: GuidedCondition[] = [];
	for (const [index, row] of draft.rows.entries()) {
		const leaf = leafFrom(row);
		if (typeof leaf === 'string') return { problem: leaf, row: index };
		leaves.push(leaf);
	}
	if (leaves.length === 1) return { condition: leaves[0] };
	return { condition: { type: draft.join, conditions: leaves } };
}
