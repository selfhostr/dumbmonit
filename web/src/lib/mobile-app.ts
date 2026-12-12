/**
 * Pairing helpers for Settings → Mobile app. Pure functions, no imports:
 * `tests/mobile-app.test.mjs` runs them as they are.
 */

/**
 * The address the phone will reach: the origin the browser shows plus the
 * base path of the app, without a trailing slash.
 */
export function pairingBaseUrl(origin: string, base: string): string {
	const path = base.replace(/\/+$/, '');
	return `${origin.replace(/\/+$/, '')}${path && !path.startsWith('/') ? `/${path}` : path}`;
}

/** Whole seconds left before a code issued at `issuedAt` (ms) with `lifetime` seconds runs out. */
export function secondsLeft(issuedAt: number, lifetime: number, now: number): number {
	return Math.max(0, Math.ceil(lifetime - (now - issuedAt) / 1000));
}

/** `1:45`: minutes and seconds left. */
export function clock(seconds: number): string {
	const whole = Math.max(0, Math.floor(seconds));
	return `${Math.floor(whole / 60)}:${String(whole % 60).padStart(2, '0')}`;
}
