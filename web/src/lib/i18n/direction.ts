/**
 * Text direction of the interface languages: the one place that knows which
 * languages are written right to left. Pure (no imports), so tests load it
 * directly.
 *
 * The inline script of `src/app.html` repeats `RTL_LOCALES` to set `dir`
 * before the first paint (a test keeps both lists equal); `messages.ts` then
 * calls `applyDocumentLocale` with the language actually picked. Switching
 * language reloads the page, so this runs once per page load.
 */

/** Interface languages written right to left (primary subtags). */
export const RTL_LOCALES: readonly string[] = ['ar'];

export type Direction = 'ltr' | 'rtl';

/** Whether a language tag (`ar`, `ar-EG`, `AR`) is written right to left. */
export function isRtl(locale: string | null | undefined): boolean {
	if (!locale) return false;
	const primary = locale.trim().toLowerCase().split(/[-_]/)[0];
	return RTL_LOCALES.includes(primary);
}

/** `rtl` or `ltr`, for a `dir` attribute. */
export function directionOf(locale: string | null | undefined): Direction {
	return isRtl(locale) ? 'rtl' : 'ltr';
}

/** Sets `lang` and `dir` on the document root (a no-op without a document). */
export function applyDocumentLocale(locale: string, root: { setAttribute(name: string, value: string): void } | undefined = globalThis.document?.documentElement): void {
	if (!root) return;
	root.setAttribute('lang', locale);
	root.setAttribute('dir', directionOf(locale));
}
