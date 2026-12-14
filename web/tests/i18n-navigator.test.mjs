import { test } from 'node:test';
import assert from 'node:assert/strict';
import { localeForTag, localeFromLanguages } from '../src/lib/i18n/navigator.ts';

const locales = ['en', 'fr', 'de', 'es', 'it', 'pt'];

test('tags match exactly or by primary tag', () => {
	assert.equal(localeForTag('pt-BR', locales), 'pt');
	assert.equal(localeForTag('fr-CH', locales), 'fr');
	assert.equal(localeForTag('fr', locales), 'fr');
	assert.equal(localeForTag('de_AT', locales), 'de');
	assert.equal(localeForTag('xx', locales), undefined);
	assert.equal(localeForTag('zh-CN', locales), undefined);
});

test('the first spoken language wins', () => {
	assert.equal(localeFromLanguages(['xx', 'ja', 'fr'], locales), 'fr');
	assert.equal(localeFromLanguages(['xx'], locales), undefined);
});
