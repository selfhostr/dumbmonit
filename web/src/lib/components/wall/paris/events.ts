/**
 * The Paris scene's calendar and little moments, as pure functions (no DOM, no
 * clock of their own): the tower's sparkle, the sleeping city, the moon's phase,
 * the seasons, and the calm streak that earns the fireworks.
 */

const MINUTE = 60_000;
const DAY = 86_400_000;

/** The tower twinkles for the first five minutes of every hour, whatever the hour. */
export function isSparkleMinute(date: Date): boolean {
	return date.getMinutes() < 5;
}

/** After 01:00 and until 06:00 the city sleeps: most windows go dark. */
export function windowsAsleep(date: Date): boolean {
	const h = date.getHours();
	return h >= 1 && h < 6;
}

/** Share of the windows that are lit. */
export function windowRatio(date: Date, base = 0.24): number {
	return windowsAsleep(date) ? 0.03 : base;
}

/**
 * A few windows change at once: returns a new set where `count` random
 * windows were each re-drawn lit with probability `ratio`.
 */
export function flipWindows(
	lit: ReadonlySet<number>,
	total: number,
	ratio: number,
	count: number,
	rand: () => number = Math.random
): Set<number> {
	const next = new Set(lit);
	if (total <= 0) return next;
	for (let i = 0; i < count; i++) {
		const index = Math.min(total - 1, Math.floor(rand() * total));
		if (rand() < ratio) next.add(index);
		else next.delete(index);
	}
	return next;
}

/** A random delay between two bounds, from a unit random number. */
export function delayBetween(min: number, max: number, unit: number): number {
	return Math.round(min + (max - min) * unit);
}

// --- The moon -------------------------------------------------------------------

/** A known new moon: 6 January 2000, 18:14 UTC. */
const NEW_MOON = Date.UTC(2000, 0, 6, 18, 14);
export const SYNODIC_MONTH = 29.530588;

/** Where the moon is in its cycle: 0 new, 0.25 first quarter, 0.5 full, 0.75 last quarter. */
export function moonCycle(date: Date): number {
	const days = (date.getTime() - NEW_MOON) / DAY;
	const cycle = (days / SYNODIC_MONTH) % 1;
	return cycle < 0 ? cycle + 1 : cycle;
}

/** The lit fraction of the disc, 0 … 1. */
export function moonIllumination(cycle: number): number {
	return (1 - Math.cos(2 * Math.PI * cycle)) / 2;
}

/**
 * The lit part of a moon disc of radius 64 centred on (160, 160), as an SVG
 * path: right side lit while it waxes, left side while it wanes.
 */
export function moonPath(cycle: number): string {
	const k = Math.cos(2 * Math.PI * cycle);
	const rx = Math.round(64 * Math.abs(k) * 100) / 100;
	const waxing = cycle < 0.5;
	const limb = waxing ? 1 : 0;
	const crescent = k > 0;
	// Terminator, bottom to top: it bulges toward the lit side for a crescent, away for a gibbous.
	const terminator = waxing ? (crescent ? 0 : 1) : crescent ? 1 : 0;
	return `M160 96 A64 64 0 0 ${limb} 160 224 A${rx} 64 0 0 ${terminator} 160 96 Z`;
}

/** Where the moon rides in the dark theme, all day long: the same low arc as the sun's. */
export function moonAt(date: Date): { x: number; y: number } {
	const t = (date.getHours() * 60 + date.getMinutes()) / 1440;
	return { x: Math.round(820 + 540 * t), y: Math.round(470 - 330 * Math.sin(Math.PI * t)) };
}

// --- The calendar ---------------------------------------------------------------

export type Season = 'christmas' | 'aprilfool' | null;

/** Christmas lights and snow on 24-26 December; a paper fish on 1 April. */
export function seasonOf(date: Date): Season {
	const month = date.getMonth();
	const day = date.getDate();
	if (month === 11 && day >= 24 && day <= 26) return 'christmas';
	if (month === 3 && day === 1) return 'aprilfool';
	return null;
}

// --- The calm streak ------------------------------------------------------------

/** How long the wall must stay green for the fireworks. */
export const CALM_FOR_FIREWORKS = DAY;

/** The streak's start (ms) after this reading: a problem ends it, a calm reading keeps or begins it. */
export function nextStreak(start: number | null, problems: number, now: number): number | null {
	if (problems > 0) return null;
	return start ?? now;
}

/** True once a streak is over 24 h old and its fireworks were not yet shown. */
export function fireworksDue(start: number | null, now: number, shownFor: number | null): boolean {
	return start !== null && now - start >= CALM_FOR_FIREWORKS && shownFor !== start;
}

/** Reads a stored number, null for anything else. */
export function parseStored(value: string | null): number | null {
	if (value === null) return null;
	const n = Number(value);
	return Number.isFinite(n) && n > 0 ? n : null;
}

export { MINUTE };
