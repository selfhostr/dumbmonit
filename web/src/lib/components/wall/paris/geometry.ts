/**
 * The Paris scene's architecture, as geometry on a 1920 × 1080 stage.
 *
 * Built once, deterministically (a seeded generator, so every wall draws the
 * same city): a far roofline with the Sacré-Cœur on its hill and the Arc de
 * Triomphe in the haze, the Opéra Garnier, the Eiffel Tower with its lattice,
 * and a row of Haussmann buildings — limestone fronts, zinc mansards, dormers,
 * chimney stacks and window grids — then our rooftop's props.
 *
 * The wall's board covers the left of the stage (problems, x < ~720 at every
 * desktop size) and the top right (the clock, x > ~1460, y < ~300): every
 * landmark stands in the middle and lower right, where the scene stays seen.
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

/**
 * A path drawn in local units (origin at the foot, y up is negative) moved to
 * the stage: every number pair is a point. Only M, L, C, Q and Z are used.
 */
function place(d: string, ox: number, oy: number, s = 1): string {
	return d.replace(/(-?\d+(?:\.\d+)?) (-?\d+(?:\.\d+)?)/g, (_, x: string, y: string) =>
		`${r1(ox + Number(x) * s)} ${r1(oy + Number(y) * s)}`
	);
}

/** Montmartre, in the haze between the board and the tower: the hill, then the Sacré-Cœur. */
const SC_X = 840;
const SC_Y = 764;
export const BUTTE = place('M-170 90 C-110 44 -56 8 0 2 C56 8 110 44 170 90 Z', SC_X, SC_Y);
export const SACRE_COEUR = place(
	[
		// nave and porch
		'M-46 4 L-46 -26 L46 -26 L46 4 Z',
		// the great dome: drum, ovoid dome, lantern and its point
		'M-20 -24 L-20 -54 L20 -54 L20 -24 Z',
		'M-23 -52 C-23 -78 -11 -96 0 -100 C11 -96 23 -78 23 -52 Z',
		'M-5 -98 L-5 -110 L5 -110 L5 -98 Z M-6 -109 L0 -120 L6 -109 Z',
		// the two front domes
		'M-43 -24 L-43 -36 L-29 -36 L-29 -24 Z M-44 -34 C-44 -46 -40 -52 -36 -54 C-32 -52 -28 -46 -28 -34 Z M-37 -53 L-36 -60 L-35 -53 Z',
		'M29 -24 L29 -36 L43 -36 L43 -24 Z M28 -34 C28 -46 32 -52 36 -54 C40 -52 44 -46 44 -34 Z M35 -53 L36 -60 L37 -53 Z',
		// the campanile, behind on the right
		'M52 4 L52 -78 L66 -78 L66 4 Z M50 -76 C50 -88 55 -94 59 -96 C63 -94 68 -88 68 -76 Z M58 -95 L59 -104 L60 -95 Z'
	].join(' '),
	SC_X,
	SC_Y
);
/** The porch's three arches, in the hill's shade. */
export const SACRE_COEUR_SHADE = place(
	'M-30 4 L-30 -10 Q-30 -16 -24 -16 Q-18 -16 -18 -10 L-18 4 Z M-6 4 L-6 -12 Q-6 -18 0 -18 Q6 -18 6 -12 L6 4 Z M18 4 L18 -10 Q18 -16 24 -16 Q30 -16 30 -10 L30 4 Z',
	SC_X,
	SC_Y
);

/** The Arc de Triomphe, far off between the tower and the Opéra: one great arch, its attic, its reliefs. */
const ARC_X = 1372;
const ARC_Y = 848;
export const ARC = place(
	// body with the arch cut through (even-odd), cornice, attic, top cornice
	'M-48 0 L-48 -80 L48 -80 L48 0 Z M-16 0 L-16 -46 C-16 -58 -8 -64 0 -64 C8 -64 16 -58 16 -46 L16 0 Z ' +
		'M-52 -80 L-52 -86 L52 -86 L52 -80 Z M-48 -86 L-48 -104 L48 -104 L48 -86 Z M-51 -104 L-51 -109 L51 -109 L51 -104 Z',
	ARC_X,
	ARC_Y
);
export const ARC_RELIEFS = place(
	'M-42 -10 L-42 -40 L-24 -40 L-24 -10 Z M24 -10 L24 -40 L42 -40 L42 -10 Z M-44 -94 L44 -94 L44 -92 L-44 -92 Z',
	ARC_X,
	ARC_Y
);

/**
 * The Opéra Garnier, under the clock's column but below it: the stage house's
 * gable with Apollo raising his lyre, the green copper dome, and the façade —
 * corner pavilions crowned with gilded winged groups, the loggia of paired
 * columns whose tall windows light up in the evening, the attic.
 */
const OP_X = 1600;
const OP_Y = 846;
const opera = (d: string) => place(d, OP_X, OP_Y);
const LOGGIA_BAYS = 7;
const BAY = 184 / LOGGIA_BAYS;
const bayCentre = (k: number) => -92 + BAY * (k + 0.5);

export const OPERA = {
	gable: opera('M-70 -126 L-70 -178 L0 -214 L70 -178 L70 -126 Z'),
	dome: opera(
		'M-76 -124 C-74 -160 -42 -182 0 -184 C42 -182 74 -160 76 -124 Z M-11 -182 L-11 -192 C-9 -200 9 -200 11 -192 L11 -182 Z'
	),
	ribs: opera(
		'M0 -184 L0 -126 M-24 -180 C-34 -162 -40 -146 -42 -126 M24 -180 C34 -162 40 -146 42 -126 ' +
			'M-50 -170 C-60 -156 -64 -142 -66 -126 M50 -170 C60 -156 64 -142 66 -126 M-74 -132 L74 -132'
	),
	facade: opera(
		'M-130 0 L-130 -112 L130 -112 L130 0 Z M-122 -112 L-122 -132 L122 -132 L122 -112 Z ' +
			'M-132 0 L-132 -142 L-92 -142 L-92 0 Z M92 0 L92 -142 L132 -142 L132 0 Z ' +
			'M-136 -142 Q-112 -160 -88 -142 Z M88 -142 Q112 -160 136 -142 Z M-34 -132 L-34 -140 L34 -140 L34 -132 Z'
	),
	shade: opera(
		'M-136 -116 L136 -116 L136 -110 L-136 -110 Z M-126 -136 L126 -136 L126 -131 L-126 -131 Z ' +
			'M-132 -48 L132 -48 L132 -44 L-132 -44 Z M-136 -146 L-88 -146 L-88 -142 L-136 -142 Z M88 -146 L136 -146 L136 -142 L88 -142 Z'
	),
	columns: opera(
		Array.from({ length: LOGGIA_BAYS + 1 }, (_, k) => {
			const b = Math.round((-92 + BAY * k) * 10) / 10;
			return `M${b - 5} -52 L${b - 5} -104 L${b - 2} -104 L${b - 2} -52 Z M${b + 2} -52 L${b + 2} -104 L${b + 5} -104 L${b + 5} -52 Z`;
		}).join(' ')
	),
	/** Loggia, pavilion and ground-floor openings: lit in the evening. */
	windows: opera(
		[
			...Array.from({ length: LOGGIA_BAYS }, (_, k) => {
				const c = Math.round(bayCentre(k) * 10) / 10;
				return `M${c - 6} -56 L${c - 6} -90 Q${c - 6} -98 ${c} -98 Q${c + 6} -98 ${c + 6} -90 L${c + 6} -56 Z`;
			}),
			...[-112, 112].map(
				(c) =>
					`M${c - 6} -58 L${c - 6} -92 Q${c - 6} -100 ${c} -100 Q${c + 6} -100 ${c + 6} -92 L${c + 6} -58 Z ` +
					`M${c - 6} -122 Q${c - 6} -128 ${c} -128 Q${c + 6} -128 ${c + 6} -122 Q${c + 6} -116 ${c} -116 Q${c - 6} -116 ${c - 6} -122 Z`
			),
			...Array.from({ length: LOGGIA_BAYS }, (_, k) => {
				const c = Math.round(bayCentre(k) * 10) / 10;
				return `M${c - 8} 0 L${c - 8} -30 Q${c - 8} -40 ${c} -40 Q${c + 8} -40 ${c + 8} -30 L${c + 8} 0 Z`;
			})
		].join(' ')
	),
	/** The gilded bronzes: a winged genius with two seated figures on each pavilion, Apollo and his lyre on the gable. */
	gilt: [
		...[-112, 112].map((c) =>
			place(
				'M-9 0 L9 0 L7 -6 L-7 -6 Z M-17 0 C-17 -10 -11 -14 -7 -10 L-7 0 Z M17 0 C17 -10 11 -14 7 -10 L7 0 Z ' +
					'M-3 -6 L-4 -26 C-4 -30 4 -30 4 -26 L3 -6 Z M-3 -32 C-3 -36 3 -36 3 -32 C3 -28 -3 -28 -3 -32 Z ' +
					'M-2 -24 C-12 -28 -19 -40 -17 -54 C-13 -44 -7 -36 -1 -30 Z M2 -24 C12 -28 19 -40 17 -54 C13 -44 7 -36 1 -30 Z ' +
					'M-3 -26 L-8 -42 L-6 -43 L-1 -28 Z M3 -26 L8 -42 L6 -43 L1 -28 Z',
				OP_X + c,
				OP_Y - 152
			)
		),
		place(
			'M-6 0 L6 0 L5 -5 L-5 -5 Z M-3 -5 L-3 -24 C-3 -28 3 -28 3 -24 L3 -5 Z M-3 -30 C-3 -34 3 -34 3 -30 C3 -26 -3 -26 -3 -30 Z ' +
				'M-3 -24 L-6 -38 L-4 -38 L-1 -26 Z M3 -24 L6 -38 L4 -38 L1 -26 Z ' +
				'M-8 -38 C-10 -46 -6 -52 -3 -48 L3 -48 C6 -52 10 -46 8 -38 Z',
			OP_X,
			OP_Y - 214
		),
		// the two Pegasus finials at the ends of the gable
		...[-70, 70].map((c) =>
			place('M-5 0 L5 0 L5 -8 C5 -12 2 -14 0 -12 L-2 -16 L-4 -10 C-6 -8 -5 -4 -5 0 Z', OP_X + c, OP_Y - 178)
		)
	].join(' ')
};

// --- The Eiffel Tower ---------------------------------------------------------

/**
 * Tower anchor: centre of the base, in stage units. The tower is drawn in its
 * own units (780 high, the real 324 m) and scaled down so its feet and the
 * great arch stand clear of the roofs in front.
 */
export const TOWER_X = 1130;
export const TOWER_BASE = 838;
const TOWER_SCALE = 0.92;
const TOWER_H = 780;

/**
 * Half-width of the tower's silhouette at height `h` (0 at the base, up to
 * 780), after the real profile: 125 m square at the feet, about 70 m at the
 * first floor (57 m up), 41 m at the second (115 m), 18 m at the top (276 m).
 */
function halfWidth(h: number): number {
	const keys: [number, number][] = [
		[0, 150],
		[128, 86],
		[146, 80],
		[272, 50],
		[286, 45],
		[655, 12],
		[700, 8]
	];
	for (let i = 1; i < keys.length; i++) {
		const [h0, w0] = keys[i - 1];
		const [h1, w1] = keys[i];
		if (h <= h1) {
			// A slight concave curve between keys, like the real profile.
			const t = (h - h0) / (h1 - h0);
			return w0 + (w1 - w0) * (1 - Math.pow(1 - t, 1.5));
		}
	}
	return 6;
}

/** Stage coordinates from tower-local ones (x from the axis, h up from the base). */
const tx = (x: number) => r1(TOWER_X + x * TOWER_SCALE);
const ty = (h: number) => r1(TOWER_BASE - h * TOWER_SCALE);

function shaft(h0: number, h1: number, steps = 10): string {
	let left = '';
	let right = '';
	for (let i = 0; i <= steps; i++) {
		const h = h0 + ((h1 - h0) * i) / steps;
		const w = halfWidth(h);
		left += `${i === 0 ? 'M' : 'L'}${tx(-w)} ${ty(h)} `;
		right = `L${tx(w)} ${ty(h)} ` + right;
	}
	return left + right + 'Z';
}

export const TOWER = [
	// legs, with the great arch cut out between them
	`${shaft(0, 128)} M${tx(-96)} ${ty(0)} C${tx(-88)} ${ty(58)} ${tx(-46)} ${ty(96)} ${tx(0)} ${ty(100)} C${tx(46)} ${ty(96)} ${tx(88)} ${ty(58)} ${tx(96)} ${ty(0)} Z`,
	// first platform, wider than the legs, as the real gallery
	`M${tx(-100)} ${ty(128)} L${tx(100)} ${ty(128)} L${tx(96)} ${ty(146)} L${tx(-96)} ${ty(146)} Z`,
	// second section: the legs still apart under the second floor
	`${shaft(146, 272)} M${tx(-46)} ${ty(146)} C${tx(-40)} ${ty(180)} ${tx(-20)} ${ty(200)} ${tx(0)} ${ty(202)} C${tx(20)} ${ty(200)} ${tx(40)} ${ty(180)} ${tx(46)} ${ty(146)} Z`,
	// second platform
	`M${tx(-58)} ${ty(272)} L${tx(58)} ${ty(272)} L${tx(54)} ${ty(288)} L${tx(-54)} ${ty(288)} Z`,
	// the long shaft
	shaft(288, 655, 14),
	// top platform, cabin, spire
	`M${tx(-22)} ${ty(655)} L${tx(22)} ${ty(655)} L${tx(20)} ${ty(670)} L${tx(-20)} ${ty(670)} Z`,
	`M${tx(-11)} ${ty(670)} L${tx(11)} ${ty(670)} L${tx(8)} ${ty(704)} L${tx(-8)} ${ty(704)} Z`,
	`M${tx(-4)} ${ty(704)} L${tx(-1.5)} ${ty(TOWER_H)} L${tx(1.5)} ${ty(TOWER_H)} L${tx(4)} ${ty(704)} Z`
].join(' ');

/** The lattice: zig-zag bracing up each section, plus the platform rails. */
export const TOWER_LATTICE = (() => {
	let d = '';
	const zig = (h0: number, h1: number, step: number, inset: number) => {
		let flip = false;
		for (let h = h0; h < h1 - 2; h += step) {
			const a = halfWidth(h) - inset;
			const b = halfWidth(Math.min(h1, h + step)) - inset;
			d += flip
				? `M${tx(-a)} ${ty(h)} L${tx(b)} ${ty(h + step)} `
				: `M${tx(a)} ${ty(h)} L${tx(-b)} ${ty(h + step)} `;
			flip = !flip;
		}
	};
	zig(296, 640, 30, 3);
	zig(150, 268, 30, 6);
	// the legs: braced on each side of the arch
	for (const side of [-1, 1]) {
		for (let h = 6; h < 124; h += 26) {
			const outer = halfWidth(h) - 6;
			const outerTop = halfWidth(h + 26) - 6;
			d += `M${tx(side * outer)} ${ty(h)} L${tx(side * (outerTop - 26))} ${ty(h + 26)} `;
			d += `M${tx(side * (outer - 30))} ${ty(h)} L${tx(side * outerTop)} ${ty(h + 26)} `;
		}
	}
	d += `M${tx(-96)} ${ty(138)} L${tx(96)} ${ty(138)} M${tx(-54)} ${ty(281)} L${tx(54)} ${ty(281)}`;
	return d;
})();

/** Points inside the silhouette for the hourly sparkle (and the lights along it at night). */
export const TOWER_SPARKS: { x: number; y: number; delay: number }[] = (() => {
	const rand = seeded(91);
	const out: { x: number; y: number; delay: number }[] = [];
	for (let i = 0; i < 70; i++) {
		const h = 20 + Math.pow(rand(), 0.8) * 660;
		const w = halfWidth(h) - 4;
		out.push({ x: tx((rand() * 2 - 1) * w), y: ty(h), delay: Math.round(rand() * 2400) });
	}
	return out;
})();

export const TOWER_TOP = { x: TOWER_X, y: ty(TOWER_H) };

// --- Haussmann row ------------------------------------------------------------

export interface Building {
	facade: string;
	shade: string;
	roof: string;
	chimneys: string;
	windows: { x: number; y: number; w: number; h: number }[];
	/** Chimney stacks: left edge and the top of their pots. */
	stacks: { x: number; y: number }[];
}

/**
 * Between the tower and the Opéra the row is two storeys lower (the Champ de
 * Mars, the Place de l'Opéra): the great arch, the Arc and the Opéra's loggia
 * show over it.
 */
const LOW_FROM = 950;
const LOW_TO = 1750;

/** One row of buildings: limestone front, balcony line, zinc mansard with dormers, chimney stacks. */
function haussmannRow(seed: number): Building {
	const rand = seeded(seed);
	let facade = '';
	let shade = '';
	let roof = '';
	let chimneys = '';
	const windows: Building['windows'] = [];
	const stacks: Building['stacks'] = [];
	let x = -30;
	while (x < STAGE_W + 30) {
		const w = 150 + Math.round(rand() * 90);
		const tall = 812 + Math.round(rand() * 46);
		const low = x + w > LOW_FROM && x < LOW_TO;
		const top = low ? 876 + Math.round(((tall - 812) / 46) * 12) : tall;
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
			// Nothing in front of the tower's legs.
			if (Math.abs(sx + 13 - TOWER_X) < 150) continue;
			stacks.push({ x: sx, y: sy - 28 });
			chimneys += `M${sx} ${sy} L${sx} ${sy - 20} L${sx + 26} ${sy - 20} L${sx + 26} ${sy} Z `;
			for (let p = 0; p < 3; p++) {
				const px = sx + 3 + p * 8;
				chimneys += `M${px} ${sy - 20} L${px} ${sy - 28} L${px + 5} ${sy - 28} L${px + 5} ${sy - 20} Z `;
			}
		}
		x += w;
	}
	return { facade, shade, roof, chimneys, windows, stacks };
}

export const HAUSSMANN = haussmannRow(4);

/** The chimney that smokes: the stack nearest the gap between the Arc and the Opéra. */
export const SMOKE_AT = HAUSSMANN.stacks.reduce((best, stack) =>
	Math.abs(stack.x - 1430) < Math.abs(best.x - 1430) ? stack : best
);

/** Which windows are lit, re-rolled now and then; about a quarter of them. */
export function litWindows(seed: number, count: number, ratio = 0.24): Set<number> {
	const rand = seeded(seed);
	const lit = new Set<number>();
	for (let i = 0; i < count; i++) if (rand() < ratio) lit.add(i);
	return lit;
}

// --- Our rooftop --------------------------------------------------------------

/** An ellipse as four cubic curves (local units), turned by `deg`. */
function ellipse(cx: number, cy: number, rx: number, ry: number, deg = 0): string {
	const a = (deg * Math.PI) / 180;
	const k = 0.5523;
	const pt = (x: number, y: number) =>
		`${r1(cx + x * Math.cos(a) - y * Math.sin(a))} ${r1(cy + x * Math.sin(a) + y * Math.cos(a))}`;
	return (
		`M${pt(rx, 0)} C${pt(rx, k * ry)} ${pt(k * rx, ry)} ${pt(0, ry)} ` +
		`C${pt(-k * rx, ry)} ${pt(-rx, k * ry)} ${pt(-rx, 0)} ` +
		`C${pt(-rx, -k * ry)} ${pt(-k * rx, -ry)} ${pt(0, -ry)} ` +
		`C${pt(k * rx, -ry)} ${pt(rx, -k * ry)} ${pt(rx, 0)} Z`
	);
}

/** Mimi's croissant, on the parapet right under her beak: five rolled lobes, horns curving down. */
export const CROISSANT_AT = { x: 1676, y: LEDGE_Y - 2 };
export const CROISSANT = (() => {
	const at = (d: string) => place(d, CROISSANT_AT.x, CROISSANT_AT.y, 1.4);
	return {
		/** Back to front: the horns, the shoulders, the belly. */
		lobes: [
			ellipse(-35, -6, 11, 6, -31),
			ellipse(35, -6, 11, 6, 31),
			ellipse(-22, -12, 13, 10, -20),
			ellipse(22, -12, 13, 10, 20),
			ellipse(0, -16, 17, 15)
		].map(at),
		shine: at('M-8 -26 Q0 -30 8 -26 M-28 -18 Q-23 -21 -17 -20 M28 -18 Q23 -21 17 -20'),
		/** The bitten corner: a notch of crumbs where Mimi pecks. */
		crumbs: at('M-30 -2 L-26 -2 L-26 2 L-30 2 Z M-38 0 L-35 0 L-35 3 L-38 3 Z M-20 1 L-17 1 L-17 4 L-20 4 Z')
	};
})();

/** The flower box on the parapet: a slatted planter, stems, leaves and geraniums in bloom. */
const BOX_X = 1322;
const BOX_Y = LEDGE_Y - 10;
const bloom = (cx: number, cy: number) =>
	Array.from({ length: 5 }, (_, i) => {
		const a = (i / 5) * Math.PI * 2 - Math.PI / 2;
		return ellipse(cx + Math.cos(a) * 6, cy + Math.sin(a) * 6, 5, 5);
	}).join(' ');
const BLOOMS: [number, number][] = [
	[-42, -78],
	[-18, -90],
	[6, -82],
	[30, -92],
	[50, -74]
];
export const PLANTER = {
	box: place('M-58 0 L-60 -34 L60 -34 L58 0 Z M-52 0 L-52 6 L-42 6 L-42 0 Z M42 0 L42 6 L52 6 L52 0 Z', BOX_X, BOX_Y),
	rim: place('M-64 -34 L64 -34 L64 -41 L-64 -41 Z', BOX_X, BOX_Y),
	slats: place('M-59 -22 L59 -22 M-58 -11 L58 -11 M-30 -34 L-29 0 M0 -34 L0 0 M30 -34 L29 0', BOX_X, BOX_Y),
	stems: place(
		BLOOMS.map(([x, y]) => `M${Math.round(x * 0.8)} -40 Q${x - 4} ${Math.round((y - 40) / 2)} ${x} ${y + 6}`).join(' '),
		BOX_X,
		BOX_Y
	),
	leaves: place(
		[
			ellipse(-48, -48, 12, 6, -30),
			ellipse(-26, -52, 12, 6, 25),
			ellipse(-4, -50, 12, 6, -20),
			ellipse(20, -52, 12, 6, 30),
			ellipse(44, -48, 12, 6, -25),
			ellipse(58, -46, 9, 5, 20)
		].join(' '),
		BOX_X,
		BOX_Y
	),
	petals: place(BLOOMS.map(([x, y]) => bloom(x, y)).join(' '), BOX_X, BOX_Y),
	hearts: place(BLOOMS.map(([x, y]) => ellipse(x, y, 3, 3)).join(' '), BOX_X, BOX_Y)
};

/** The street lamp stands on the parapet, cast-iron foot and all; Jules naps on its lantern. */
export const LAMP_X = 1800;
export const LAMP_POST = place(
	'M-16 0 L-12 -14 L12 -14 L16 0 Z M-9 -14 C-7 -22 -5 -26 -4 -34 L4 -34 C5 -26 7 -22 9 -14 Z ' +
		'M-4 -34 L-4 -152 L4 -152 L4 -34 Z M-7 -92 L7 -92 L7 -86 L-7 -86 Z',
	LAMP_X,
	LEDGE_Y - 10
);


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
