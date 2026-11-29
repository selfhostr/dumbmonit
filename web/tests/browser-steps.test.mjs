// Steps of a browser scenario (`browser`). Run: npm test
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
	MAX_STEPS,
	emptyStep,
	moveStep,
	parseSteps,
	secretMarks,
	serializeSteps,
	stepIssues,
	stepsValid,
	testOptions,
	tooManySteps
} from '../src/lib/components/device-form/browser-steps.ts';

const step = (o = {}) => ({ ...emptyStep(), ...o });
const goto = step({ action: 'goto', url: '/login' });

test('serialising keeps the fields of the action only, and parses back', () => {
	const steps = [
		goto,
		step({ action: 'fill', selector: ' #user ', value: '{{secret.username}}', url: 'ignored' }),
		step({ action: 'press', key: 'Enter' }),
		step({ action: 'wait_for', waitMode: 'text', text: 'Dashboard', state: 'visible', selector: 'ignored' }),
		step({ action: 'assert_text', text: 'Hi', negate: true }),
		step({ action: 'assert_url', urlMode: 'regex', pattern: '^/home' }),
		step({ action: 'sleep', ms: '250', name: ' pause ' })
	];
	const json = JSON.parse(serializeSteps(steps));
	assert.deepEqual(json, [
		{ action: 'goto', url: '/login' },
		{ action: 'fill', selector: '#user', value: '{{secret.username}}' },
		{ action: 'press', key: 'Enter' },
		{ action: 'wait_for', text: 'Dashboard', state: 'visible' },
		{ action: 'assert_text', text: 'Hi', negate: true },
		{ action: 'assert_url', regex: '^/home' },
		{ action: 'sleep', ms: 250, name: 'pause' }
	]);
	const back = parseSteps(serializeSteps(steps));
	assert.equal(back.length, 7);
	assert.equal(back[3].waitMode, 'text');
	assert.equal(back[5].urlMode, 'regex');
	assert.equal(back[6].ms, '250');
	assert.equal(serializeSteps(back), serializeSteps(steps));
});

test('no step gives an empty tag; bad input parses to nothing', () => {
	assert.equal(serializeSteps([]), '');
	assert.deepEqual(parseSteps(undefined), []);
	assert.deepEqual(parseSteps('not json'), []);
	assert.deepEqual(parseSteps('{"a":1}'), []);
});

test('the first step must be a goto', () => {
	const issues = stepIssues([step({ action: 'click', selector: 'a' })]);
	assert.deepEqual(issues.get(0), [{ kind: 'first_goto' }]);
	assert.equal(stepIssues([goto, step({ action: 'click', selector: 'a' })]).size, 0);
});

test('missing fields are reported per action', () => {
	const issues = stepIssues([
		step({ action: 'goto' }),
		step({ action: 'wait_for', waitMode: 'text' }),
		step({ action: 'assert_url', urlMode: 'equals' }),
		step({ action: 'press' })
	]);
	assert.deepEqual(issues.get(0), [{ kind: 'missing', field: 'url' }]);
	assert.deepEqual(issues.get(1), [{ kind: 'missing', field: 'text' }]);
	assert.deepEqual(issues.get(2), [{ kind: 'missing', field: 'equals' }]);
	assert.deepEqual(issues.get(3), [{ kind: 'missing', field: 'key' }]);
});

test('secret placeholders are only allowed in the value of fill and select', () => {
	assert.deepEqual(secretMarks('a {{ secret.password }} b {{secret.totp|x}}'), ['password', 'totp']);
	const ok = stepIssues([goto, step({ action: 'fill', selector: '#p', value: '{{secret.password}}' }), step({ action: 'select', selector: '#s', value: '{{secret.token}}' })]);
	assert.equal(ok.size, 0);
	const bad = stepIssues([
		step({ action: 'goto', url: 'https://x/{{secret.token}}' }),
		step({ action: 'fill', selector: '#{{secret.username}}', value: 'a' }),
		step({ action: 'assert_text', text: '{{secret.password}}' }),
		step({ action: 'fill', selector: '#p', value: '{{secret.nope}}' })
	]);
	assert.deepEqual(bad.get(0), [{ kind: 'secret_misplaced', field: 'url' }]);
	assert.deepEqual(bad.get(1), [{ kind: 'secret_misplaced', field: 'selector' }]);
	assert.deepEqual(bad.get(2), [{ kind: 'secret_misplaced', field: 'text' }]);
	assert.deepEqual(bad.get(3), [{ kind: 'secret_unknown', name: 'nope' }]);
});

test('limits: string length, sleep range, regex length, step count', () => {
	const long = 'x'.repeat(2049);
	assert.deepEqual(stepIssues([step({ action: 'goto', url: long })]).get(0), [{ kind: 'too_long', field: 'url' }]);
	assert.equal(stepIssues([goto, step({ action: 'sleep', ms: '10000' })]).size, 0);
	assert.deepEqual(stepIssues([goto, step({ action: 'sleep', ms: '10001' })]).get(1), [{ kind: 'sleep_range' }]);
	assert.deepEqual(stepIssues([goto, step({ action: 'sleep', ms: '-1' })]).get(1), [{ kind: 'sleep_range' }]);
	assert.deepEqual(stepIssues([goto, step({ action: 'sleep', ms: '1.5' })]).get(1), [{ kind: 'sleep_range' }]);
	const regex = stepIssues([goto, step({ action: 'assert_url', urlMode: 'regex', pattern: 'a'.repeat(513) })]);
	assert.deepEqual(regex.get(1), [{ kind: 'regex_long' }]);
	assert.equal(stepIssues([goto, step({ action: 'assert_url', urlMode: 'contains', pattern: 'a'.repeat(513) })]).size, 0);
	const many = Array.from({ length: MAX_STEPS + 1 }, () => goto);
	assert.equal(tooManySteps(many), true);
	assert.equal(stepsValid(many), false);
	assert.equal(stepsValid(many.slice(0, MAX_STEPS)), true);
	assert.equal(stepsValid([]), false);
});

test('exactly one of equals/contains/regex and selector/text is written', () => {
	const [wait, url] = JSON.parse(serializeSteps([step({ action: 'wait_for', selector: '#a', text: 'b' }), step({ action: 'assert_url', pattern: '/x' })]));
	assert.deepEqual(wait, { action: 'wait_for', selector: '#a' });
	assert.deepEqual(url, { action: 'assert_url', contains: '/x' });
});

test('moving a step', () => {
	assert.deepEqual(moveStep(['a', 'b', 'c'], 0, 2), ['b', 'c', 'a']);
	const same = ['a'];
	assert.equal(moveStep(same, 0, 3), same);
});

test('test options are typed for the API', () => {
	assert.deepEqual(
		testOptions({ steps: '[]', timeout_seconds: '30', insecure_tls: 'true', allow_private_targets: 'false', viewport: '800x600', user_agent: '' }),
		{ timeout_seconds: 30, insecure_tls: true, allow_private_targets: false, viewport: '800x600' }
	);
});

test('the catalogue keeps the step editors instead of falling back to a text field', async () => {
	const { readFileSync } = await import('node:fs');
	const source = readFileSync(new URL('../src/lib/api/types/collectors.ts', import.meta.url), 'utf8');
	const list = source.match(/const OPTION_INPUTS[^=]*= \[([^\]]*)\]/)?.[1] ?? '';
	for (const input of ['steps', 'browser_steps']) assert.ok(list.includes(`'${input}'`), input);
});
