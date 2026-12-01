/**
 * Drawn network maps: the arithmetic of a plan, with no DOM and no Svelte (so
 * `npm test` runs it as it is). A device sits at a fraction (0 to 1) of the
 * plan's width and height; the canvas draws in a plan whose long side is
 * always `PLAN_LONG_SIDE` units, whatever the resolution of the background
 * image, so a node and its label keep the same size on every map.
 */
import type { NetworkMapPlaced, TopologyEdge } from '#lib/api/index.js';

/** Long side of the drawing space, in units (the short one follows the plan's ratio). */
export const PLAN_LONG_SIDE = 1200;

/** Keep a dragged node this far from the edge, as a fraction, so its label stays on the plan. */
export const EDGE_MARGIN = 0.02;

export function clamp01(value: number): number {
	if (!Number.isFinite(value)) return 0.5;
	return Math.min(1, Math.max(0, value));
}

/** Size of the drawing space for a plan of `width` by `height`. */
export function planSize(width: number, height: number): { width: number; height: number } {
	const w = width > 0 && Number.isFinite(width) ? width : 16;
	const h = height > 0 && Number.isFinite(height) ? height : 9;
	const scale = PLAN_LONG_SIDE / Math.max(w, h);
	return { width: Math.round(w * scale), height: Math.round(h * scale) };
}

/** A position in the plan, as a fraction, from a point of the drawing space. */
export function toFraction(point: { x: number; y: number }, plan: { width: number; height: number }): { x: number; y: number } {
	return {
		x: Math.round(Math.min(1 - EDGE_MARGIN, Math.max(EDGE_MARGIN, point.x / plan.width)) * 10000) / 10000,
		y: Math.round(Math.min(1 - EDGE_MARGIN, Math.max(EDGE_MARGIN, point.y / plan.height)) * 10000) / 10000
	};
}

/** Where a placed device is drawn, in the drawing space. */
export function toPoint(placed: { x: number; y: number }, plan: { width: number; height: number }): { x: number; y: number } {
	return { x: placed.x * plan.width, y: placed.y * plan.height };
}

/**
 * Fits points laid out elsewhere (the automatic map) into the plan: the
 * bounding box is scaled to the plan keeping its proportions, centred, with a
 * margin all around. The result is a list of fractions.
 */
export function fitToPlan(points: { id: string; x: number; y: number }[], plan: { width: number; height: number }, margin = 0.07): NetworkMapPlaced[] {
	if (points.length === 0) return [];
	const xs = points.map((p) => p.x);
	const ys = points.map((p) => p.y);
	const minX = Math.min(...xs);
	const minY = Math.min(...ys);
	const spanX = Math.max(...xs) - minX;
	const spanY = Math.max(...ys) - minY;
	const roomX = plan.width * (1 - 2 * margin);
	const roomY = plan.height * (1 - 2 * margin);
	// One axis may have no extent (a single node, a straight row): it is then centred.
	const scale = Math.min(spanX > 0 ? roomX / spanX : Infinity, spanY > 0 ? roomY / spanY : Infinity);
	const k = Number.isFinite(scale) ? scale : 1;
	const offsetX = (plan.width - spanX * k) / 2;
	const offsetY = (plan.height - spanY * k) / 2;
	return points.map((p) => ({
		node: p.id,
		...toFraction({ x: offsetX + (p.x - minX) * k, y: offsetY + (p.y - minY) * k }, plan)
	}));
}

/** Pitch of the grid a new device is dropped on, as fractions of the plan. */
const STEP_X = 0.1;
const STEP_Y = 0.14;
/** A new device never lands closer than this to a placed one, in fractions. */
const MIN_GAP = 0.06;

/**
 * Free spots for devices just added to a map: the cells of a grid, left to
 * right then top to bottom, skipping any cell too close to a placed device
 * (or to one chosen a moment ago). Deterministic: the same map gives the
 * same spots.
 */
export function freeSpots(placed: { x: number; y: number }[], count: number): { x: number; y: number }[] {
	const taken = placed.map((p) => ({ x: p.x, y: p.y }));
	const spots: { x: number; y: number }[] = [];
	const columns = Math.floor((1 - 2 * 0.06) / STEP_X) + 1;
	for (let cell = 0; spots.length < count && cell < 2000; cell++) {
		const x = 0.06 + (cell % columns) * STEP_X;
		const y = 0.08 + Math.floor(cell / columns) * STEP_Y;
		if (y > 1 - EDGE_MARGIN) {
			// The plan is full: the rest piles up at the bottom edge, still draggable.
			spots.push({ x: Math.min(1 - EDGE_MARGIN, x), y: 1 - EDGE_MARGIN });
			continue;
		}
		if (taken.some((t) => Math.abs(t.x - x) < MIN_GAP && Math.abs(t.y - y) < MIN_GAP * 0.8)) continue;
		spots.push({ x, y });
		taken.push({ x, y });
	}
	return spots;
}

/** Sources that say "these two are cabled", the surest first. */
const CABLE_ORDER = ['lldp', 'l2', 'manual'];

/**
 * A pair of devices is drawn with one line, even when the topology knows two
 * links between them (a declared parent and an LLDP neighbour): the one
 * that carries traffic wins, then the cabling, then the first seen.
 */
export function oneLinkPerPair<T extends Pick<TopologyEdge, 'from' | 'to' | 'source' | 'traffic'>>(edges: T[]): T[] {
	const rank = (edge: T) => {
		const cable = CABLE_ORDER.indexOf(edge.source);
		return (edge.traffic ? 0 : 100) + (cable === -1 ? CABLE_ORDER.length : cable);
	};
	const best = new Map<string, T>();
	for (const edge of edges) {
		if (edge.from === edge.to) continue;
		const key = edge.from < edge.to ? `${edge.from}|${edge.to}` : `${edge.to}|${edge.from}`;
		const current = best.get(key);
		if (!current || rank(edge) < rank(current)) best.set(key, edge);
	}
	return [...best.values()];
}

/** The devices a map holds, in the order they were placed: `placed` with one entry moved. */
export function moved(placed: NetworkMapPlaced[], node: string, point: { x: number; y: number }): NetworkMapPlaced[] {
	return placed.map((p) => (p.node === node ? { node, x: point.x, y: point.y } : p));
}

/** Straight link between two circles of radius `r`, trimmed at their rims; `null` when they overlap. */
export function straightLink(a: { x: number; y: number }, b: { x: number; y: number }, r: number): { path: string; mid: { x: number; y: number } } | null {
	const dx = b.x - a.x;
	const dy = b.y - a.y;
	const length = Math.hypot(dx, dy);
	if (length <= r * 2 + 2) return null;
	const ux = dx / length;
	const uy = dy / length;
	const f = (n: number) => Math.round(n * 10) / 10;
	const start = { x: a.x + ux * r, y: a.y + uy * r };
	const end = { x: b.x - ux * r, y: b.y - uy * r };
	return {
		path: `M${f(start.x)},${f(start.y)} L${f(end.x)},${f(end.y)}`,
		mid: { x: f((a.x + b.x) / 2), y: f((a.y + b.y) / 2) }
	};
}
