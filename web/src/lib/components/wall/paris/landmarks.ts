/**
 * The Paris scene's far monuments, drawn in code on the 1920 × 1080 stage:
 * the Opéra Garnier, the Arc de Triomphe, and the Sacré-Cœur on its butte.
 *
 * Each one is authored once in its own local units (roughly metres, origin at
 * the middle of its base, y pointing down as in SVG) and projected onto the
 * stage with a position and a scale, so its proportions stay those of the real
 * building. Only absolute M, L, C, Q and Z commands are used, so projecting is
 * a matter of scaling every coordinate pair.
 *
 * All of it sits in the middle and on the right of the stage: the wall's board
 * covers the left third (the problems list) and the top right corner (the
 * clock), and nothing remarkable may hide behind either.
 *
 * Colours are CSS custom properties set by `daylight.ts`, so the monuments
 * follow the hour like the rest of the city; the far ones take paler, hazier
 * tones than the Opéra, which stands closer.
 */

const r1 = (n: number) => Math.round(n * 10) / 10;

/** Projects a local path: every coordinate pair scaled by `k` and moved to (`ox`, `oy`). */
function place(d: string, ox: number, oy: number, k: number): string {
	let even = true;
	return d.replace(/-?\d+(?:\.\d+)?/g, (n) => {
		const v = Number(n);
		const out = even ? r1(ox + v * k) : r1(oy + v * k);
		even = !even;
		return String(out);
	});
}

/** An arch opening: a rectangle from the ground up to `spring`, closed by a half circle. */
function archway(cx: number, half: number, ground: number, spring: number): string {
	const c = 0.5523 * half;
	return (
		`M${cx - half} ${ground} L${cx - half} ${spring} ` +
		`C${cx - half} ${spring - c} ${cx - c} ${spring - half} ${cx} ${spring - half} ` +
		`C${cx + c} ${spring - half} ${cx + half} ${spring - c} ${cx + half} ${spring} ` +
		`L${cx + half} ${ground} Z `
	);
}

const rect = (x: number, y: number, w: number, h: number) =>
	`M${x} ${y} L${x + w} ${y} L${x + w} ${y + h} L${x} ${y + h} Z `;

/** One monument: its paint layers, back to front, each a path and the custom property it fills with. */
export interface Landmark {
	layers: { d: string; fill: string }[];
	/** Windows that light up after dark (stage coordinates). */
	windows: string;
}

// --- Opéra Garnier -------------------------------------------------------------

/**
 * The palace seen from the avenue: the arcade, the loggia of paired columns
 * with its bay windows, the two corner pavilions with their rounded pediments,
 * the attic, the low copper dome with its crown, the stage-house gable behind
 * it with Apollo raising his lyre, and the two gilded winged groups on the
 * corners. About 72 m wide; projected 3.3 px a metre.
 */
export const OPERA_X = 905;
export const OPERA_BASE = 812;
const OPERA_K = 3.3;

export const OPERA: Landmark = (() => {
	let gable = '';
	let copper = '';
	let stone = '';
	let shade = '';
	let gold = '';
	let windows = '';

	// The stage-house roof behind the dome: a steep copper gable.
	gable += 'M-16 -44 L16 -44 L16 -49 L0 -63 L-16 -49 Z ';

	// The dome: a drum, then a low cap with a crown and its small lantern.
	copper += 'M-19 -40 L19 -40 L19 -44 C19 -52.5 10.5 -58.5 0 -59 C-10.5 -58.5 -19 -52.5 -19 -44 Z ';
	copper += 'M-3.4 -58.6 L3.4 -58.6 L3.4 -61 C3.4 -63 1.6 -64.1 0 -64.3 C-1.6 -64.1 -3.4 -63 -3.4 -61 Z ';

	// The body: arcade storey, loggia, entablature, attic.
	stone += rect(-36, -12, 72, 12);
	stone += rect(-27, -31, 54, 19);
	stone += rect(-28, -34, 56, 3);
	stone += rect(-26, -40, 52, 6);
	// The pavilions, slightly taller, crowned by rounded pediments.
	for (const side of [-1, 1]) {
		const a = side < 0 ? -36 : 27;
		stone += rect(a, -34, 9, 22);
		stone += `M${a - 0.6} -34 C${a + 1} -37.4 ${a + 8} -37.4 ${a + 9.6} -34 Z `;
	}

	// Shadows: the arcade's arches, between the paired columns, the cornices.
	for (let i = 0; i < 7; i++) {
		const cx = -24 + i * 8;
		shade += archway(cx, 2.4, 0, -6.5);
	}
	for (const cx of [-31.5, 31.5]) shade += archway(cx, 2, 0, -6.5);
	shade += rect(-36, -12.6, 72, 1.1);
	shade += rect(-28.4, -31.4, 56.8, 0.9);
	shade += rect(-26.4, -36, 52.8, 0.8);
	// Paired columns: the bays between the pairs read as shade, the shafts as stone.
	for (let i = 0; i < 7; i++) {
		const cx = -21 + i * 7;
		shade += rect(cx - 2.2, -29.6, 4.4, 16.8);
		windows += archway(cx, 1.5, -15.5, -24.5);
		// a round oculus above each bay
		windows += `M${cx - 1.1} -27.2 C${cx - 1.1} -28.6 ${cx + 1.1} -28.6 ${cx + 1.1} -27.2 C${cx + 1.1} -25.8 ${cx - 1.1} -25.8 ${cx - 1.1} -27.2 Z `;
	}
	for (const cx of [-31.5, 31.5]) {
		shade += rect(cx - 3, -29.6, 6, 16.8);
		windows += archway(cx, 1.6, -15, -24);
	}
	// The attic's sculpted masks: small dark panels in a row.
	for (let i = 0; i < 9; i++) shade += rect(-22 + i * 5.5 - 1, -39, 2, 2.6);
	// The dome's gilded ribs and the gable's edges.
	for (const x of [-12, -6, 0, 6, 12]) {
		const top = -59 + (x * x) / 30;
		gold += `M${x - 0.35} -44 L${x * 0.86 - 0.3} ${top + 1.4} L${x * 0.86 + 0.3} ${top + 1.4} L${x + 0.35} -44 Z `;
	}
	gold += rect(-19, -44.8, 38, 0.8);
	gold += 'M-0.5 -64.3 L-0.3 -66.4 L0.3 -66.4 L0.5 -64.3 Z ';
	// Apollo on the gable's peak, lyre raised.
	gold += 'M-1.4 -63 L1.4 -63 L1 -66 L2.4 -70.5 L1.2 -70.8 L0.4 -67.6 L-0.4 -67.6 L-0.8 -68.8 L-1.6 -68.4 L-1 -66 Z ';
	gold += 'M1.4 -70.6 C0.8 -73.4 4.2 -73.4 3.6 -70.6 Z ';
	// The winged groups on the pavilions: a figure, two raised wings.
	for (const side of [-1, 1]) {
		const x = side * 31.5;
		gold += `M${x - 2.6} -38 L${x + 2.6} -38 L${x + 1.8} -40.4 L${x - 1.8} -40.4 Z `;
		gold += `M${x - 1.1} -40.4 L${x + 1.1} -40.4 L${x + 0.9} -45 L${x - 0.9} -45 Z `;
		gold += `M${x - 0.9} -45 C${x - 1} -46.4 ${x + 1} -46.4 ${x + 0.9} -45 Z `;
		gold += `M${x - 0.6} -43.6 C${x - 3} -45 ${x - 5} -47.6 ${x - 5.6} -50.4 C${x - 3.6} -49.4 ${x - 1.6} -47 ${x - 0.2} -44.6 Z `;
		gold += `M${x + 0.6} -43.6 C${x + 3} -45 ${x + 5} -47.6 ${x + 5.6} -50.4 C${x + 3.6} -49.4 ${x + 1.6} -47 ${x + 0.2} -44.6 Z `;
	}

	const p = (d: string) => place(d, OPERA_X, OPERA_BASE, OPERA_K);
	return {
		layers: [
			{ d: p(gable), fill: 'var(--opera-copper-2)' },
			{ d: p(copper), fill: 'var(--opera-copper)' },
			{ d: p(stone), fill: 'var(--opera)' },
			{ d: p(shade), fill: 'var(--opera-shade)' },
			{ d: p(gold), fill: 'var(--opera-gold)' }
		],
		windows: p(windows)
	};
})();

// --- Arc de Triomphe -----------------------------------------------------------

/**
 * The arch at the top of the Champs-Élysées, far off: the great vault, the
 * sculpted groups on its feet, the reliefs above them, the frieze and the
 * attic. 45 m wide and 50 m high; projected 2.1 px a metre.
 */
const ARC_X = 1388;
const ARC_BASE = 802;
const ARC_K = 2.1;

export const ARC: Landmark = (() => {
	const body = rect(-22.5, -46, 45, 46) + rect(-23.5, -50, 47, 4);
	let shade = '';
	shade += rect(-23.5, -36.6, 47, 1.2);
	shade += rect(-22.5, -33.4, 45, 2.2);
	shade += rect(-23.5, -46.4, 47, 0.8);
	// Reliefs above the groups, and the groups on the feet.
	for (const side of [-1, 1]) {
		const x = side * 15;
		shade += rect(x - 5, -29, 10, 4);
		shade += `M${x - 3} -6 L${x + 3} -6 L${x + 2.4} -15 C${x + 1.6} -18 ${x - 1.6} -18 ${x - 2.4} -15 Z `;
	}
	// The attic's row of shields.
	for (let i = 0; i < 9; i++) shade += rect(-20 + i * 5 - 0.9, -44, 1.8, 2.4);
	const vault = archway(0, 7.3, 0, -21.5);
	const p = (d: string) => place(d, ARC_X, ARC_BASE, ARC_K);
	return {
		layers: [
			{ d: p(body), fill: 'var(--mono)' },
			{ d: p(shade), fill: 'var(--mono-shade)' },
			{ d: p(vault), fill: 'var(--mono-void)' }
		],
		windows: ''
	};
})();

// --- Montmartre and the Sacré-Cœur -----------------------------------------------

/**
 * The butte, on the right where the board leaves the sky open, and the
 * basilica on its crest: the porch of three arches under its pediment, the
 * four small domes, the tall drum and the great ovoid dome with its lantern,
 * and the campanile behind. About 85 m wide; projected 1.95 px a metre.
 */
const SACRE_X = 1640;
const SACRE_BASE = 772;
const SACRE_K = 1.95;

/** The hill, closed at the bottom of the stage. */
export const BUTTE =
	'M1380 1080 L1380 860 C1440 840 1500 790 1580 774 C1620 768 1660 768 1700 772 ' +
	'C1790 782 1860 820 1960 842 L1960 1080 Z';

/** A few trees on the slope: rounded crowns. */
export const BUTTE_TREES = (() => {
	let d = '';
	const trees: [number, number, number][] = [
		[1478, 812, 11],
		[1500, 800, 9],
		[1528, 792, 12],
		[1752, 784, 10],
		[1778, 792, 12],
		[1806, 802, 9],
		[1840, 812, 11]
	];
	for (const [x, y, r] of trees) {
		const c = 0.5523 * r;
		d += `M${x - r} ${y} C${x - r} ${y - c} ${x - c} ${y - r} ${x} ${y - r} C${x + c} ${y - r} ${x + r} ${y - c} ${x + r} ${y} C${x + r} ${y + c * 0.6} ${x - r} ${y + c * 0.6} ${x - r} ${y} Z `;
	}
	return d;
})();

/** An ovoid dome on a drum, standing at `cx`, its drum top at `y`, half-width `w`, rising `h`. */
function ovoid(cx: number, y: number, w: number, h: number): string {
	return (
		`M${cx - w} ${y} C${cx - w * 1.08} ${y - h * 0.55} ${cx - w * 0.5} ${y - h * 0.95} ${cx} ${y - h} ` +
		`C${cx + w * 0.5} ${y - h * 0.95} ${cx + w * 1.08} ${y - h * 0.55} ${cx + w} ${y} Z `
	);
}

export const SACRE_COEUR: Landmark = (() => {
	// The campanile, behind and to the right.
	let back = rect(20, -70, 9, 70) + rect(19, -73, 11, 3);
	back += ovoid(24.5, -73, 4, 8) + rect(24, -86, 1, 5);

	let body = '';
	// Wings and the main block.
	body += rect(-40, -22, 80, 22);
	body += rect(-24, -32, 48, 32);
	// The pediment over the porch.
	body += 'M-13 -32 L13 -32 L0 -40 Z ';
	// The four small domes: two on the front corners, two on the wings.
	for (const side of [-1, 1]) {
		body += rect(side * 20 - 4, -38, 8, 6);
		body += ovoid(side * 20, -38, 4, 9);
		body += rect(side * 20 - 0.4, -50, 0.8, 4);
		body += rect(side * 36 - 3, -28, 6, 6);
		body += ovoid(side * 36, -28, 3, 6.5);
		body += rect(side * 36 - 0.3, -37, 0.6, 3);
	}
	// The great drum, its dome and lantern.
	body += rect(-14, -50, 28, 18);
	body += rect(-15.5, -52, 31, 2);
	body += ovoid(0, -52, 14, 28);
	body += rect(-2.6, -86, 5.2, 6);
	body += ovoid(0, -86, 3, 4.6);
	body += rect(-0.35, -95, 0.7, 4.5) + rect(-1.4, -93.4, 2.8, 0.6);

	let shade = '';
	// The porch's three arches and the wings' windows.
	for (const x of [-7, 0, 7]) shade += archway(x, 2.4, 0, -8);
	for (const side of [-1, 1]) {
		for (const x of [28, 34]) shade += archway(side * x, 1.3, -6, -12);
		shade += archway(side * 18, 1.6, -18, -25);
	}
	// The drum's windows, the cornices.
	for (let i = 0; i < 7; i++) shade += archway(-10.5 + i * 3.5, 0.9, -36, -43);
	shade += rect(-24, -22.6, 48, 0.8);
	shade += rect(-15.5, -50.4, 31, 0.6);
	shade += rect(-40, -22.6, 16, 0.6) + rect(24, -22.6, 16, 0.6);
	// The rose window under the pediment.
	shade += 'M-2.4 -25 C-2.4 -28.2 2.4 -28.2 2.4 -25 C2.4 -21.8 -2.4 -21.8 -2.4 -25 Z ';

	const p = (d: string) => place(d, SACRE_X, SACRE_BASE, SACRE_K);
	return {
		layers: [
			{ d: p(back), fill: 'var(--mono-shade)' },
			{ d: p(body), fill: 'var(--sacre)' },
			{ d: p(shade), fill: 'var(--mono-shade)' }
		],
		windows: ''
	};
})();
