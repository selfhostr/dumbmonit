// Text direction: one list of right-to-left languages, and the layout written with logical
// properties so that it mirrors. Run: npm test
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { RTL_LOCALES, applyDocumentLocale, directionOf, isRtl } from '../src/lib/i18n/direction.ts';

test('Arabic and its regional tags read right to left, the rest left to right', () => {
	for (const tag of ['ar', 'ar-EG', 'AR', 'ar_SA']) assert.equal(isRtl(tag), true, tag);
	for (const tag of ['en', 'fr', 'zh-Hans', 'pt-BR', 'tr', '', null, undefined]) assert.equal(isRtl(tag), false, String(tag));
	assert.equal(directionOf('ar'), 'rtl');
	assert.equal(directionOf('ja'), 'ltr');
});

test('lang and dir land on the document root', () => {
	const attrs = new Map();
	const root = { setAttribute: (name, value) => attrs.set(name, value) };
	applyDocumentLocale('ar', root);
	assert.deepEqual(Object.fromEntries(attrs), { lang: 'ar', dir: 'rtl' });
	applyDocumentLocale('fr', root);
	assert.deepEqual(Object.fromEntries(attrs), { lang: 'fr', dir: 'ltr' });
	assert.doesNotThrow(() => applyDocumentLocale('ar', undefined));
});

test('every right-to-left language is an interface language', () => {
	const settings = JSON.parse(readFileSync(new URL('../project.inlang/settings.json', import.meta.url), 'utf8'));
	for (const locale of RTL_LOCALES) assert.ok(settings.locales.includes(locale), locale);
});

test('app.html guesses the direction from the same list before the first paint', () => {
	const html = readFileSync(new URL('../src/app.html', import.meta.url), 'utf8');
	const found = html.match(/var RTL_LOCALES = (\[[^\]]*\]);/);
	assert.ok(found, 'RTL_LOCALES not found in src/app.html');
	assert.deepEqual(JSON.parse(found[1].replace(/'/g, '"')), [...RTL_LOCALES]);
});

// Physical directional classes do not mirror in right-to-left: use ms-/me-/ps-/pe-,
// inset-s-/inset-e-, text-start/end, border-s/e, rounded-s/e instead. The few that
// must stay physical (geometry measured in pixels, centring) are listed here.
const ALLOWED = new Map([
	['lib/ui/Tabs.svelte', ['left-0']], // the ink bar follows offsetLeft
	['lib/components/reports/SlaSheet.svelte', ['border-l']], // a chart axis, kept left to right
	// Device safe-area insets (notch, rounded corners) are physical sides of the screen, whatever the text direction
	['routes/+layout.svelte', ['pl-[var(--safe-left', 'pr-[var(--safe-right']]
]);
/** Centring (`left-1/2` with `-translate-x-1/2`) is the same in both directions. */
const NEUTRAL = new Set(['left-1/2', 'right-aligned', 'right-to-left']);
const PHYSICAL =
	/(?<=^|[\s"'`{(])(?:[a-z0-9[\]&_@/.-]*:)*!?(-?(?:ml|mr|pl|pr|left|right|rounded-[lr]|rounded-[tb][lr]|border-[lr]|scroll-m[lr]|scroll-p[lr])(?:-[^\s"'`}),]+)?|text-(?:left|right)|float-(?:left|right))(?=$|[\s"'`}),])/gm;

function* sources(dir) {
	for (const entry of readdirSync(dir, { withFileTypes: true })) {
		const path = join(dir, entry.name);
		if (entry.isDirectory()) {
			if (entry.name !== 'paraglide') yield* sources(path);
		} else if (/\.(svelte|ts)$/.test(entry.name)) yield path;
	}
}

test('no physical left/right utility classes in web/src', () => {
	const root = new URL('../src/', import.meta.url).pathname;
	const found = [];
	for (const file of sources(root)) {
		const rel = file.slice(root.length);
		const allowed = ALLOWED.get(rel) ?? [];
		for (const match of readFileSync(file, 'utf8').matchAll(PHYSICAL)) {
			const util = match[1];
			if (/^-?(ml|mr|pl|pr|left|right)$/.test(util) || NEUTRAL.has(util)) continue;
			if (!allowed.includes(util)) found.push(`${rel}: ${util}`);
		}
	}
	assert.deepEqual(found, []);
});
