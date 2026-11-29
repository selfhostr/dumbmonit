import { test } from 'node:test';
import assert from 'node:assert/strict';
import { localeForTag, localeFromLanguages } from '../src/lib/i18n/navigator.ts';

const locales = ['en', 'fr', 'pt', 'pt-BR', 'zh-Hans', 'zh-Hant', 'ar'];

test('Chinese tags map to the right script', () => {
	for (const tag of ['zh-TW', 'zh-HK', 'zh-MO', 'zh-Hant', 'zh-Hant-TW', 'zh_tw']) {
		assert.equal(localeForTag(tag, locales), 'zh-Hant', tag);
	}
	for (const tag of ['zh', 'zh-CN', 'zh-SG', 'zh-Hans', 'zh-Hans-CN']) {
		assert.equal(localeForTag(tag, locales), 'zh-Hans', tag);
	}
});

test('other tags match exactly or by primary tag', () => {
	assert.equal(localeForTag('pt-BR', locales), 'pt-BR');
	assert.equal(localeForTag('fr-CH', locales), 'fr');
	assert.equal(localeForTag('ar-EG', locales), 'ar');
	assert.equal(localeForTag('ar', locales), 'ar');
	assert.equal(localeForTag('xx', locales), undefined);
});

test('the first spoken language wins', () => {
	assert.equal(localeFromLanguages(['xx', 'zh-TW', 'fr'], locales), 'zh-Hant');
	assert.equal(localeFromLanguages(['xx'], locales), undefined);
});
