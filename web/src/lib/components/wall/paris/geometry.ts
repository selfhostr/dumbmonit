/**
 * The Paris scene's architecture, as geometry on a 1920 × 1080 stage.
 *
 * Built once, deterministically (a seeded generator, so every wall draws the
 * same city): a far roofline, the Eiffel Tower with its lattice, and a row of
 * Haussmann buildings — limestone fronts, zinc mansards, dormers, chimney
 * stacks and window grids. The far monuments live in `landmarks.ts`.
 */

export const STAGE_W = 1920;
export const STAGE_H = 1080;
/** The top of the parapet the pigeons walk on. */
export const LEDGE_Y = 962;

/** mulberry32: a tiny deterministic generator. */
function seeded(seed: number): () => number {
	let a = seed >>> 0;
	return () => {
		a = (a + 0x6d2b79f5) >>> 0;
		let t = a;
		t = Math.imul(t ^ (t >>> 15), t | 1);
		t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
		return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
	};
}

const r1 = (n: number) => Math.round(n * 10) / 10;

// --- Far roofline -------------------------------------------------------------

/** A distant roofline: blocks with mansard shoulders and chimneys, closed at the bottom. */
function roofline(seed: number, from: number, to: number, base: number, spread: number): string {
	const rand = seeded(seed);
	let x = from;
	let d = `M${from} ${STAGE_H} L${from} ${base}`;
	while (x < to) {
		const w = 70 + rand() * 120;
		const h = base - rand() * spread;
		const shoulder = 8 + rand() * 10;
		d += ` L${r1(x)} ${r1(h + shoulder)} L${r1(x + shoulder)} ${r1(h)}`;
		// One or two chimneys on the ridge.
		const chimneys = rand() < 0.7 ? 1 + Math.floor(rand() * 2) : 0;
		for (let i = 0; i < chimneys; i++) {
			const cx = x + shoulder + 10 + rand() * (w - 2 * shoulder - 30);
			d += ` L${r1(cx)} ${r1(h)} L${r1(cx)} ${r1(h - 14)} L${r1(cx + 9)} ${r1(h - 14)} L${r1(cx + 9)} ${r1(h)}`;
		}
		d += ` L${r1(x + w - shoulder)} ${r1(h)} L${r1(x + w)} ${r1(h + shoulder)}`;
		x += w;
	}
	d += ` L${to} ${STAGE_H} Z`;
	return d;
}

export const FAR_BACK = roofline(7, -20, 1940, 818, 46);
export const FAR_FRONT = roofline(23, -20, 1940, 850, 34);

// --- The Eiffel Tower ---------------------------------------------------------

/**
 * Tower anchor: centre of the base, and its height, in stage units. The real
 * tower is 330 m to the tip of its antenna: 2.24 units a metre. The base
 * stands high enough for the great arch to clear the roofs in front.
 */
export const TOWER_X = 1165;
export const TOWER_BASE = 834;
const TOWER_H = 740;
const M = TOWER_H / 330;

/** Platform heights, in stage units: 57 m, 115 m and 276 m. */
const FLOOR_1 = 57 * M;
const FLOOR_2 = 115 * M;
const FLOOR_3 = 276 * M;

/**
 * Half-width of the tower's silhouette at height `h` (stage units up from the
 * base). Eiffel's profile is close to an exponential: 62.5 m from the axis at
 * the ground, 35 m at the first floor, 20 m at the second, a few metres at the top.
 */
function halfWidth(h: number): number {
	const metres = h / M;
	return (61 * Math.exp(-0.0108 * metres) + 1.5) * M;
}

/** Stage coordinates from tower-local ones (x from the axis, h up from the base). */
const tx = (x: number) => r1(TOWER_X + x);
const ty = (h: number) => r1(TOWER_BASE - h);

/** The silhouette between two heights, as a closed polygon. */
function shaft(h0: number, h1: number, steps = 10, grow = 0): string {
	let left = '';
	let right = '';
	for (let i = 0; i <= steps; i++) {
		const h = h0 + ((h1 - h0) * i) / steps;
		const w = halfWidth(h) + grow;
		left += `${i === 0 ? 'M' : 'L'}${tx(-w)} ${ty(h)} `;
		right = `L${tx(w)} ${ty(h)} ` + right;
	}
	return left + right + 'Z';
}

/** An opening between the legs: from ±`half` at `h0`, a pointed curve up to `apex`. */
function opening(half: number, h0: number, apex: number, round = 0.55): string {
	const k = (apex - h0) * round;
	return (
		`M${tx(-half)} ${ty(h0)} C${tx(-half)} ${ty(h0 + k)} ${tx(-half * 0.42)} ${ty(apex)} ${tx(0)} ${ty(apex)} ` +
		`C${tx(half * 0.42)} ${ty(apex)} ${tx(half)} ${ty(h0 + k)} ${tx(half)} ${ty(h0)} Z`
	);
}

const platform = (h: number, half: number, thick: number) =>
	`M${tx(-half)} ${ty(h)} L${tx(half)} ${ty(h)} L${tx(half - 2)} ${ty(h + thick)} L${tx(-half + 2)} ${ty(h + thick)} Z`;

/** Inner edge of the legs at the ground, and how high the great arch rises. */
const LEG_INNER = 36 * M;
const ARCH_TOP = 47 * M;

export const TOWER = [
	// the four legs (two seen), with the great arch between them
	`${shaft(0, FLOOR_1, 12)} ${opening(LEG_INNER, 0, ARCH_TOP, 0.62)}`,
	// first floor: the deep gallery
	platform(FLOOR_1, halfWidth(FLOOR_1) + 9, 15),
	// between the first and the second floor, the legs still part
	`${shaft(FLOOR_1 + 15, FLOOR_2, 10)} ${opening(halfWidth(FLOOR_1 + 15) - 15, FLOOR_1 + 15, FLOOR_2 - 18, 0.5)}`,
	// second floor
	platform(FLOOR_2, halfWidth(FLOOR_2) + 6, 11),
	// the long shaft, light still showing between the legs for a while
	`${shaft(FLOOR_2 + 11, FLOOR_3, 16)} ${opening(halfWidth(FLOOR_2 + 11) - 8, FLOOR_2 + 11, FLOOR_2 + 150, 0.4)}`,
	// third floor, the top cabin, the lantern, the antenna
	platform(FLOOR_3, 21, 12),
	`M${tx(-12)} ${ty(FLOOR_3 + 12)} L${tx(12)} ${ty(FLOOR_3 + 12)} L${tx(9)} ${ty(FLOOR_3 + 40)} L${tx(-9)} ${ty(FLOOR_3 + 40)} Z`,
	`M${tx(-6)} ${ty(FLOOR_3 + 40)} L${tx(6)} ${ty(FLOOR_3 + 40)} L${tx(4.5)} ${ty(FLOOR_3 + 62)} L${tx(-4.5)} ${ty(FLOOR_3 + 62)} Z`,
	`M${tx(-2)} ${ty(FLOOR_3 + 62)} L${tx(-1)} ${ty(TOWER_H)} L${tx(1)} ${ty(TOWER_H)} L${tx(2)} ${ty(FLOOR_3 + 62)} Z`
].join(' ');

/** The lattice: crossed bracing in each leg and up the shaft, the galleries' arcades and rails. */
export const TOWER_LATTICE = (() => {
	let d = '';
	/** Bracing along one leg, between its outer edge and an inner edge `inner(h)`. */
	const leg = (side: number, h0: number, h1: number, step: number, inner: (h: number) => number) => {
		for (let h = h0; h < h1 - 4; h += step) {
			const top = Math.min(h1, h + step);
			const o0 = halfWidth(h) - 3;
			const o1 = halfWidth(top) - 3;
			const i0 = inner(h) + 3;
			const i1 = inner(top) + 3;
			d += `M${tx(side * o0)} ${ty(h)} L${tx(side * i1)} ${ty(top)} `;
			d += `M${tx(side * i0)} ${ty(h)} L${tx(side * o1)} ${ty(top)} `;
			d += `M${tx(side * i1)} ${ty(top)} L${tx(side * o1)} ${ty(top)} `;
		}
	};
	// below the first floor: the inner edge follows the arch
	const archInner = (h: number) => {
		const t = Math.min(1, h / ARCH_TOP);
		return LEG_INNER * Math.sqrt(Math.max(0, 1 - t * t * t));
	};
	for (const side of [-1, 1]) {
		leg(side, 4, FLOOR_1, 26, (h) => Math.max(archInner(h), halfWidth(h) - 62));
		leg(side, FLOOR_1 + 15, FLOOR_2, 24, (h) => Math.max(4, halfWidth(h) - 22));
	}
	// up the shaft: crossed bays, closing in
	for (let h = FLOOR_2 + 14; h < FLOOR_3 - 6; h += 28) {
		const top = Math.min(FLOOR_3, h + 28);
		const a = halfWidth(h) - 3;
		const b = halfWidth(top) - 3;
		d += `M${tx(-a)} ${ty(h)} L${tx(b)} ${ty(top)} M${tx(a)} ${ty(h)} L${tx(-b)} ${ty(top)} `;
		d += `M${tx(-b)} ${ty(top)} L${tx(b)} ${ty(top)} `;
	}
	// the first floor's arcade, a row of small arches under its rail
	const g1 = halfWidth(FLOOR_1) + 7;
	const arches = 9;
	for (let i = 0; i < arches; i++) {
		const a = -g1 + (2 * g1 * i) / arches + 2;
		const b = -g1 + (2 * g1 * (i + 1)) / arches - 2;
		const mid = (a + b) / 2;
		d += `M${tx(a)} ${ty(FLOOR_1 + 2)} Q${tx(mid)} ${ty(FLOOR_1 + 12)} ${tx(b)} ${ty(FLOOR_1 + 2)} `;
	}
	d += `M${tx(-g1)} ${ty(FLOOR_1 + 12)} L${tx(g1)} ${ty(FLOOR_1 + 12)} `;
	const g2 = halfWidth(FLOOR_2) + 4;
	d += `M${tx(-g2)} ${ty(FLOOR_2 + 6)} L${tx(g2)} ${ty(FLOOR_2 + 6)} `;
	d += `M${tx(-19)} ${ty(FLOOR_3 + 6)} L${tx(19)} ${ty(FLOOR_3 + 6)}`;
	return d;
})();

/** Points on the ironwork for the hourly sparkle (and the lights along it at night). */
export const TOWER_SPARKS: { x: number; y: number; delay: number }[] = (() => {
	const rand = seeded(91);
	const out: { x: number; y: number; delay: number }[] = [];
	while (out.length < 70) {
		const h = 10 + Math.pow(rand(), 0.8) * (FLOOR_3 - 10);
		const w = halfWidth(h) - 4;
		const x = (rand() * 2 - 1) * w;
		// Not in the light between the legs.
		if (h < ARCH_TOP && Math.abs(x) < LEG_INNER + 4) continue;
		if (h > FLOOR_1 + 15 && h < FLOOR_2 - 18 && Math.abs(x) < halfWidth(h) - 18) continue;
		out.push({ x: tx(x), y: ty(h), delay: Math.round(rand() * 2400) });
	}
	return out;
})();

export const TOWER_TOP = { x: TOWER_X, y: TOWER_BASE - TOWER_H };

// --- Haussmann row ------------------------------------------------------------

export interface Building {
	facade: string;
	shade: string;
	roof: string;
	chimneys: string;
	/** Top-left corner of each chimney stack. */
	stacks: { x: number; y: number }[];
	windows: { x: number; y: number; w: number; h: number }[];
}

/** One row of buildings: limestone front, balcony line, zinc mansard with dormers, chimney stacks. */
function haussmannRow(seed: number): Building {
	const rand = seeded(seed);
	let facade = '';
	let shade = '';
	let roof = '';
	let chimneys = '';
	const stacks: Building['stacks'] = [];
	const windows: Building['windows'] = [];
	let x = -30;
	while (x < STAGE_W + 30) {
		const w = 150 + Math.round(rand() * 90);
		const top = 812 + Math.round(rand() * 46);
		const roofH = 34 + Math.round(rand() * 12);
		facade += `M${x} ${top} L${x + w} ${top} L${x + w} ${STAGE_H} L${x} ${STAGE_H} Z `;
		// a quiet party-wall shadow between neighbours
		shade += `M${x + w - 5} ${top} L${x + w} ${top} L${x + w} ${STAGE_H} L${x + w - 5} ${STAGE_H} Z `;
		// cornice, then the balcony running along the second floor
		shade += `M${x - 3} ${top} L${x + w + 3} ${top} L${x + w + 3} ${top + 5} L${x - 3} ${top + 5} Z `;
		shade += `M${x + 4} ${top + 58} L${x + w - 4} ${top + 58} L${x + w - 4} ${top + 62} L${x + 4} ${top + 62} Z `;
		// mansard
		const inset = 14;
		roof += `M${x + 2} ${top} L${x + inset} ${top - roofH} L${x + w - inset} ${top - roofH} L${x + w - 2} ${top} Z `;
		// dormers with small pediments
		const cols = Math.max(3, Math.floor((w - 24) / 32));
		const pitch = (w - 24) / cols;
		for (let c = 0; c < cols; c++) {
			const cx = x + 12 + pitch * c + pitch / 2;
			if (c % 2 === 0) {
				roof += `M${r1(cx - 8)} ${top - 4} L${r1(cx - 8)} ${top - 22} L${r1(cx)} ${top - 30} L${r1(cx + 8)} ${top - 22} L${r1(cx + 8)} ${top - 4} Z `;
				windows.push({ x: r1(cx - 4), y: top - 20, w: 8, h: 13 });
			}
			// window grid on the front
			for (let row = 0; row < 6; row++) {
				const wy = top + 16 + row * 42;
				if (wy + 24 > STAGE_H) break;
				windows.push({ x: r1(cx - 6), y: wy, w: 12, h: 24 });
			}
		}
		// chimney stacks on the roof
		const count = 1 + Math.floor(rand() * 2);
		for (let s = 0; s < count; s++) {
			const sx = Math.round(x + inset + 10 + rand() * (w - 2 * inset - 40));
			const sy = top - roofH;
			chimneys += `M${sx} ${sy} L${sx} ${sy - 20} L${sx + 26} ${sy - 20} L${sx + 26} ${sy} Z `;
			stacks.push({ x: sx, y: sy - 28 });
			for (let p = 0; p < 3; p++) {
				const px = sx + 3 + p * 8;
				chimneys += `M${px} ${sy - 20} L${px} ${sy - 28} L${px + 5} ${sy - 28} L${px + 5} ${sy - 20} Z `;
			}
		}
		x += w;
	}
	return { facade, shade, roof, chimneys, stacks, windows };
}

export const HAUSSMANN = haussmannRow(4);

/**
 * The chimney that smokes: a stack on the row, in the open sky between the
 * tower and the butte (where the board never covers it), its pots' top middle.
 */
export const SMOKE_AT = (() => {
	const stack =
		HAUSSMANN.stacks.find((s) => s.x > 1300 && s.x < 1460) ??
		HAUSSMANN.stacks.reduce((a, b) => (Math.abs(b.x - 1380) < Math.abs(a.x - 1380) ? b : a));
	return { x: stack.x + 13, y: stack.y };
})();

/** Which windows are lit, re-rolled now and then; about a quarter of them. */
export function litWindows(seed: number, count: number, ratio = 0.24): Set<number> {
	const rand = seeded(seed);
	const lit = new Set<number>();
	for (let i = 0; i < count; i++) if (rand() < ratio) lit.add(i);
	return lit;
}

// --- Our rooftop --------------------------------------------------------------

/** Standing seams on the zinc in front of the parapet. */
export const ZINC_SEAMS = (() => {
	let d = '';
	for (let x = 24; x < STAGE_W; x += 46) d += `M${x} ${LEDGE_Y + 16} L${x} ${STAGE_H} `;
	return d;
})();

/** Drizzle: one 540-unit tile of short slanted drops, drawn three times and slid down. */
export const RAIN = (() => {
	const rand = seeded(1871);
	let d = '';
	const drops = Array.from({ length: 70 }, () => ({
		x: Math.round(rand() * STAGE_W),
		y: Math.round(rand() * 540)
	}));
	for (let tile = 0; tile < 3; tile++) {
		for (const drop of drops) d += `M${drop.x} ${drop.y + tile * 540} l-7 28 `;
	}
	return d;
})();

/** A few stars, fixed in place; some of them twinkle. */
export const STARS: { x: number; y: number; r: number; twinkle: boolean; delay: number }[] = (() => {
	const rand = seeded(1789);
	return Array.from({ length: 46 }, (_, i) => ({
		x: Math.round(rand() * STAGE_W),
		y: Math.round(20 + Math.pow(rand(), 1.4) * 560),
		r: rand() < 0.15 ? 2.4 : 1.5,
		twinkle: i % 5 === 0,
		delay: Math.round(rand() * 6000)
	}));
})();
