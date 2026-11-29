/**
 * Interface language for the browser's preferred languages. Paraglide's own
 * `preferredLanguage` strategy only matches a full tag or its first subtag,
 * so `zh-TW` or `zh-CN` would never reach `zh-Hant` or `zh-Hans`.
 * Pure, so tests load it directly.
 */

/** Subtags of Chinese written in traditional characters. */
const TRADITIONAL = new Set(['tw', 'hk', 'mo', 'hant']);

/** The interface language for one browser tag, or `undefined` when we have none. */
export function localeForTag(tag: string, locales: readonly string[]): string | undefined {
	const parts = tag.trim().replace('_', '-').toLowerCase().split('-');
	if (!parts[0]) return undefined;
	const find = (wanted: string) => locales.find((l) => l.toLowerCase() === wanted);
	const exact = find(parts.join('-'));
	if (exact) return exact;
	if (parts[0] === 'zh') {
		return find(parts.slice(1).some((p) => TRADITIONAL.has(p)) ? 'zh-hant' : 'zh-hans');
	}
	return find(parts[0]);
}

/** The first interface language the browser's list of preferences speaks. */
export function localeFromLanguages(languages: readonly string[], locales: readonly string[]): string | undefined {
	for (const tag of languages) {
		const found = localeForTag(tag, locales);
		if (found) return found;
	}
	return undefined;
}
