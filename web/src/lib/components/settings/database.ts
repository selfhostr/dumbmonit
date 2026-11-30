/**
 * Settings → Database: pure helpers shared by the section and the top banner.
 */

/** Reason codes the server sends, in display order. */
export const KNOWN_REASONS = ['database_size', 'monitor_count', 'lock_contention', 'high_availability'] as const;
export type DatabaseReason = (typeof KNOWN_REASONS)[number];

export function isKnownReason(code: string): code is DatabaseReason {
	return (KNOWN_REASONS as readonly string[]).includes(code);
}

/** The reasons as a set: deduplicated and sorted, so the order the server sends never matters. */
export function reasonSet(reasons: readonly string[]): string[] {
	return [...new Set(reasons)].sort();
}

/** Storage key of a dismissal: a new reason gives a new key, so the banner shows again. */
export function dismissKey(reasons: readonly string[]): string {
	return `dumbmonit.database-banner.dismissed:${reasonSet(reasons).join(',')}`;
}

/** The known reasons, in display order; unknown codes have no text and are left out. */
export function displayReasons(reasons: readonly string[]): DatabaseReason[] {
	const set = new Set(reasons);
	return KNOWN_REASONS.filter((code) => set.has(code));
}
