/**
 * Interface language for the browser's preferred languages: a full tag or its
 * first subtag (`fr-CH` gives `fr`, `pt-BR` gives `pt`). Pure, so tests load
 * it directly.
 */

/** The interface language for one browser tag, or `undefined` when we have none. */
export function localeForTag(tag: string, locales: readonly string[]): string | undefined {
	const parts = tag.trim().replace('_', '-').toLowerCase().split('-');
	if (!parts[0]) return undefined;
	const find = (wanted: string) => locales.find((l) => l.toLowerCase() === wanted);
	const exact = find(parts.join('-'));
	if (exact) return exact;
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
