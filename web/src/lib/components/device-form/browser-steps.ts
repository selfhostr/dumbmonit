/**
 * The steps of a browser scenario (`browser`), as the `steps` option stores
 * them: a JSON array read by `crates/server/src/browser/model.rs` and played by
 * the browser sidecar. Parsing, serialising and the checks the form can make
 * before the server does, kept apart from Svelte so they are testable.
 */

import type { BrowserRun } from '#lib/api/index.js';

export const MAX_STEPS = 30;
/** Longest text of a step, in characters. */
export const MAX_STRING = 2048;
export const MAX_REGEX = 512;
export const MAX_SLEEP_MS = 10_000;

export const ACTIONS = ['goto', 'click', 'fill', 'press', 'select', 'wait_for', 'assert_text', 'assert_url', 'sleep'] as const;
export type BrowserAction = (typeof ACTIONS)[number];

export const URL_MODES = ['equals', 'contains', 'regex'] as const;
export type UrlMode = (typeof URL_MODES)[number];

export const WAIT_MODES = ['selector', 'text'] as const;
export type WaitMode = (typeof WAIT_MODES)[number];

export const WAIT_STATES = ['', 'visible', 'hidden'] as const;

/** Placeholders a step value may use, by credential family. */
export const SECRET_PLACEHOLDERS: Record<string, string[]> = {
	web_login: ['username', 'password', 'totp'],
	api_token: ['token']
};
const KNOWN_SECRETS = ['username', 'password', 'token', 'totp'];

/**
 * One step as the form edits it: every field of every action, as text, so
 * switching the action back and forth does not lose what was typed. Only the
 * fields of the current action are written by `serializeSteps`.
 */
export interface BrowserStep {
	action: BrowserAction;
	name: string;
	url: string;
	selector: string;
	value: string;
	key: string;
	text: string;
	/** `wait_for`: `visible`, `hidden` or empty (the sidecar default). */
	state: string;
	negate: boolean;
	/** `wait_for`: what is waited for. */
	waitMode: WaitMode;
	/** `assert_url`: which comparison. */
	urlMode: UrlMode;
	/** `assert_url`: the text compared. */
	pattern: string;
	/** `sleep`, milliseconds, as typed. */
	ms: string;
}

export function emptyStep(action: BrowserAction = 'goto'): BrowserStep {
	return {
		action,
		name: '',
		url: '',
		selector: '',
		value: '',
		key: '',
		text: '',
		state: '',
		negate: false,
		waitMode: 'selector',
		urlMode: 'contains',
		pattern: '',
		ms: '1000'
	};
}

const text = (value: unknown): string => (typeof value === 'string' ? value : '');
const isAction = (value: unknown): value is BrowserAction => (ACTIONS as readonly string[]).includes(value as string);

/** The steps of a tag; anything that is not a JSON array of objects gives none. */
export function parseSteps(raw: string | undefined): BrowserStep[] {
	const source = (raw ?? '').trim();
	if (!source) return [];
	let parsed: unknown;
	try {
		parsed = JSON.parse(source);
	} catch {
		return [];
	}
	if (!Array.isArray(parsed)) return [];
	return parsed
		.filter((entry): entry is Record<string, unknown> => typeof entry === 'object' && entry !== null && !Array.isArray(entry))
		.map((entry) => {
			const step = emptyStep(isAction(entry.action) ? entry.action : 'goto');
			step.name = text(entry.name);
			step.url = text(entry.url);
			step.selector = text(entry.selector);
			step.value = text(entry.value);
			step.key = text(entry.key);
			step.text = text(entry.text);
			step.state = text(entry.state);
			step.negate = entry.negate === true;
			step.waitMode = text(entry.selector) || !text(entry.text) ? 'selector' : 'text';
			const mode = URL_MODES.find((candidate) => text(entry[candidate]));
			if (mode) {
				step.urlMode = mode;
				step.pattern = text(entry[mode]);
			}
			if (typeof entry.ms === 'number' && Number.isFinite(entry.ms)) step.ms = String(entry.ms);
			return step;
		});
}

/** The JSON object of one step: the fields of its action only, blanks left out. */
export function stepObject(step: BrowserStep): Record<string, unknown> {
	const out: Record<string, unknown> = { action: step.action };
	if (step.name.trim()) out.name = step.name.trim();
	const selector = step.selector.trim();
	switch (step.action) {
		case 'goto':
			out.url = step.url.trim();
			break;
		case 'click':
			out.selector = selector;
			break;
		case 'fill':
		case 'select':
			out.selector = selector;
			out.value = step.value;
			break;
		case 'press':
			if (selector) out.selector = selector;
			out.key = step.key.trim();
			break;
		case 'wait_for':
			if (step.waitMode === 'text') out.text = step.text;
			else out.selector = selector;
			if (step.state) out.state = step.state;
			break;
		case 'assert_text':
			out.text = step.text;
			if (selector) out.selector = selector;
			if (step.negate) out.negate = true;
			break;
		case 'assert_url':
			out[step.urlMode] = step.pattern;
			break;
		case 'sleep': {
			// A value that is not a number is kept as typed: the issue says so.
			const ms = step.ms.trim();
			out.ms = /^\d+$/.test(ms) ? Number(ms) : ms === '' ? 0 : ms;
			break;
		}
	}
	return out;
}

/** The tag for these steps, empty when there is none. */
export function serializeSteps(steps: BrowserStep[]): string {
	if (steps.length === 0) return '';
	return JSON.stringify(steps.map(stepObject));
}

/** The steps as the API takes them (`POST /api/browser/test`): an array, not a string. */
export function stepsPayload(steps: BrowserStep[]): Record<string, unknown>[] {
	return steps.map(stepObject);
}

/** The list with the step at `from` moved to `to`; unchanged when either is out of range. */
export function moveStep<T>(steps: T[], from: number, to: number): T[] {
	if (from === to || from < 0 || to < 0 || from >= steps.length || to >= steps.length) return steps;
	const next = [...steps];
	const [moved] = next.splice(from, 1);
	next.splice(to, 0, moved);
	return next;
}

/** Names of the `{{secret.x}}` placeholders of a text (any spacing, filters after `|`). */
export function secretMarks(source: string): string[] {
	const names: string[] = [];
	for (const match of source.matchAll(/\{\{\s*secret\.([A-Za-z0-9_]*)\s*(?:\|[^}]*)?\}\}/g)) names.push(match[1]);
	return names;
}

export function hasSecretMarks(source: string): boolean {
	return /\{\{\s*secret\./.test(source);
}

/** Something the form can tell before the server does. */
export type StepIssue =
	| { kind: 'first_goto' }
	| { kind: 'missing'; field: string }
	| { kind: 'too_long'; field: string }
	| { kind: 'sleep_range' }
	| { kind: 'regex_long' }
	| { kind: 'secret_misplaced'; field: string }
	| { kind: 'secret_unknown'; name: string };

/** The field a step cannot do without, by action and mode. */
function required(step: BrowserStep): [field: string, value: string][] {
	switch (step.action) {
		case 'goto':
			return [['url', step.url]];
		case 'click':
		case 'fill':
		case 'select':
			return [['selector', step.selector]];
		case 'press':
			return [['key', step.key]];
		case 'wait_for':
			return step.waitMode === 'text' ? [['text', step.text]] : [['selector', step.selector]];
		case 'assert_text':
			return [['text', step.text]];
		case 'assert_url':
			return [[step.urlMode, step.pattern]];
		case 'sleep':
			return [];
	}
}

/**
 * Issues per step index (a first step that is not `goto`, a missing field, a
 * text over the limit, a `sleep` out of range, a secret placeholder where the
 * server refuses it). Steps without issue are absent. The number of steps is
 * checked apart (`tooManySteps`).
 */
export function stepIssues(steps: BrowserStep[]): Map<number, StepIssue[]> {
	const issues = new Map<number, StepIssue[]>();
	steps.forEach((step, index) => {
		const found: StepIssue[] = [];
		if (index === 0 && step.action !== 'goto') found.push({ kind: 'first_goto' });
		for (const [field, value] of required(step)) {
			if (!value.trim()) found.push({ kind: 'missing', field });
		}
		for (const [field, value] of Object.entries(stepObject(step))) {
			if (field === 'action' || typeof value !== 'string') continue;
			if ([...value].length > MAX_STRING) found.push({ kind: 'too_long', field });
			if (!hasSecretMarks(value)) continue;
			if (field === 'value' && (step.action === 'fill' || step.action === 'select')) {
				for (const name of secretMarks(value)) {
					if (!KNOWN_SECRETS.includes(name) && !found.some((issue) => issue.kind === 'secret_unknown' && issue.name === name)) {
						found.push({ kind: 'secret_unknown', name });
					}
				}
			} else {
				found.push({ kind: 'secret_misplaced', field });
			}
		}
		if (step.action === 'assert_url' && step.urlMode === 'regex' && [...step.pattern].length > MAX_REGEX) {
			found.push({ kind: 'regex_long' });
		}
		if (step.action === 'sleep') {
			const ms = step.ms.trim();
			if (ms !== '' && (!/^\d+$/.test(ms) || Number(ms) > MAX_SLEEP_MS)) found.push({ kind: 'sleep_range' });
		}
		if (found.length > 0) issues.set(index, found);
	});
	return issues;
}

export function tooManySteps(steps: BrowserStep[]): boolean {
	return steps.length > MAX_STEPS;
}

/** True when the scenario can be sent: at least one step, within the limit, no issue. */
export function stepsValid(steps: BrowserStep[]): boolean {
	return steps.length > 0 && !tooManySteps(steps) && stepIssues(steps).size === 0;
}

/**
 * The options of a browser monitor the test call takes besides the steps:
 * every tag but `steps`, numbers and booleans typed as the API expects.
 */
export function testOptions(tags: Record<string, string>): Record<string, string | number | boolean> {
	const out: Record<string, string | number | boolean> = {};
	for (const [key, raw] of Object.entries(tags)) {
		const value = raw.trim();
		if (key === 'steps' || !value) continue;
		if (key === 'insecure_tls' || key === 'allow_private_targets') out[key] = value.toLowerCase() === 'true';
		else if (key === 'timeout_seconds' || key === 'step_timeout_seconds') {
			const number = Number(value);
			if (Number.isFinite(number)) out[key] = number;
		} else out[key] = value;
	}
	return out;
}

/** What a play of the scenario gives: the run, and where its failure screenshot is. */
export interface BrowserRunOutcome {
	run: BrowserRun;
	/** An `img` address (inline data or the stored screenshot), `null` when none was taken. */
	image: string | null;
}

/** What the form lends the step editor to play the scenario. */
export interface BrowserContext {
	/** Family of the credential chosen (`web_login`, `api_token`, `none`): decides the placeholders offered. */
	credentialKind: string;
	/** Plays the steps as typed in the form. */
	run: (steps: BrowserStep[]) => Promise<BrowserRunOutcome>;
	/** Why it cannot be played yet (no address...), `null` when it can. */
	blocked: string | null;
}
