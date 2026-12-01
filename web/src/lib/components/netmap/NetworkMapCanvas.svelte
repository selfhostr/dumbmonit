<script lang="ts">
	/**
	 * A drawn network map: the devices where they were put, over the background
	 * image of the plan, the links the topology knows between them coloured and
	 * thickened by the load of their port (weathermap), each device marked with
	 * its state.
	 *
	 * The drawing itself is `MapContent`, the one the automatic map uses, fed
	 * with a layout built here from the saved positions: a device, a link and
	 * a state look the same on both. A state is never colour only (a badge, a
	 * caption, a ring pattern), nor a load (width, dashes for errors, a label
	 * with the rate and the percentage).
	 *
	 * Editing (`editing`): a device is dragged, or moved with the arrow keys
	 * once selected (Shift for a bigger step). Positions are reported as
	 * fractions of the plan; the caller keeps them and saves.
	 */
	import { m } from '#lib/paraglide/messages.js';
	import { withBase } from '#lib/paths.js';
	import { displayState } from '#lib/format.js';
	import { alertsStore } from '#lib/stores/alerts.svelte.js';
	import { networkMapBackgroundUrl, type NetworkMapPlaced, type NetworkMapView } from '#lib/api/index.js';
	import MapContent from '#lib/components/topology/MapContent.svelte';
	import LinkTraffic from '#lib/components/topology/LinkTraffic.svelte';
	import { buildGraph, edgeKey, R_LEAF, type MapEdge, type MapLayout, type MapNode, type PlacedEdge, type PlacedNode } from '#lib/components/topology/layout.js';
	import { oneLinkPerPair, planSize, straightLink, toFraction, toPoint } from './model.js';

	interface Props {
		view: NetworkMapView;
		/** The devices to draw and where: the saved ones, or the draft being edited. */
		placed: NetworkMapPlaced[];
		editing?: boolean;
		selected?: string | null;
		onselect?: (id: string) => void;
		/** A device is being dragged or nudged: its new position, as fractions. */
		onmove?: (id: string, x: number, y: number) => void;
		/** The drag or the nudge is over: time to save. */
		oncommit?: () => void;
		/** Fill the height of the parent (the wall) instead of keeping the plan's ratio. */
		fill?: boolean;
		/** Open the panel of a link's traffic on a click (the wall has none). */
		linkPanel?: boolean;
		/** Notifies the parent of the links it drew, for its own text list. */
		onedges?: (edges: PlacedEdge[]) => void;
	}

	let { view, placed, editing = false, selected = null, onselect, onmove, oncommit, fill = false, linkPanel = true, onedges }: Props = $props();

	const plan = $derived(planSize(view.map.width, view.map.height));
	const targets = $derived(new Map(alertsStore.targets.map((t) => [t.id, t])));

	/** Every device of the map with its live state, as the automatic map reads them. */
	const nodes = $derived.by((): MapNode[] => {
		const seen = new Set<string>();
		const out: MapNode[] = [];
		for (const n of view.nodes) {
			if (seen.has(n.id)) continue;
			seen.add(n.id);
			const target = n.target_id !== null ? targets.get(n.target_id) : undefined;
			out.push({
				id: n.id,
				targetId: n.target_id,
				hostId: n.host_id,
				name: target?.name ?? n.name,
				kind: n.kind,
				group: target?.group_name ?? n.group_name,
				site: n.site,
				siteSource: n.site_source ?? null,
				subnet: n.subnet,
				vlan: n.vlan,
				vlanName: n.vlan_name,
				ips: n.ips ?? [],
				state:
					n.target_id === null
						? n.kind === 'pve_node'
							? n.running === null
								? 'unknown'
								: n.running
									? 'online'
									: 'offline'
							: n.running
								? 'running'
								: 'stopped'
						: target
							? displayState(target, alertsStore.probes.get(target.id))
							: 'unknown'
			});
		}
		return out;
	});

	const edges = $derived(
		oneLinkPerPair(view.edges).map(
			(e): MapEdge => ({
				from: e.from,
				to: e.to,
				source: e.source,
				origin: e.origin ?? 'deduced',
				correctionId: e.correction_id ?? null,
				ruleId: e.rule_id ?? null,
				fromPort: e.from_port ?? null,
				toPort: e.to_port ?? null,
				traffic: e.traffic ?? null
			})
		)
	);

	const graph = $derived(buildGraph(nodes, edges));
	const at = $derived(new Map(placed.map((p) => [p.node, toPoint(p, plan)])));

	const layout = $derived.by((): MapLayout => {
		const drawn: PlacedNode[] = [];
		for (const node of graph.nodes.values()) {
			const point = at.get(node.id);
			if (!point) continue;
			drawn.push({ node, x: point.x, y: point.y, r: R_LEAF, down: graph.down.has(node.id), impacted: graph.impacted.has(node.id) });
		}
		const lines: PlacedEdge[] = [];
		for (const e of graph.edges) {
			const a = at.get(e.from);
			const b = at.get(e.to);
			if (!a || !b) continue;
			const link = straightLink(a, b, R_LEAF);
			if (!link) continue;
			const behindOutage = [e.from, e.to].some((id) => graph.down.has(id) || graph.impacted.has(id));
			lines.push({
				key: edgeKey(e),
				from: e.from,
				to: e.to,
				source: e.source,
				style: 'mesh',
				wan: false,
				impacted: graph.down.has(e.from) || graph.impacted.has(e.from),
				path: link.path,
				arrow: null,
				mid: link.mid,
				origin: e.origin ?? 'deduced',
				fromPort: e.fromPort,
				toPort: e.toPort,
				traffic: e.traffic,
				stale: !!e.traffic && behindOutage
			});
		}
		return { nodes: drawn, edges: lines, frames: [], width: plan.width, height: plan.height };
	});

	$effect(() => {
		onedges?.(layout.edges);
	});

	const nameOf = (id: string) => graph.nodes.get(id)?.name ?? id;

	// --- Links: the traffic panel -------------------------------------------------
	let selectedLink = $state<string | null>(null);
	const linkEdge = $derived(selectedLink !== null ? (layout.edges.find((e) => e.key === selectedLink && e.traffic) ?? null) : null);
	$effect(() => {
		if (selectedLink !== null && (editing || !linkPanel || !linkEdge)) selectedLink = null;
	});

	// --- Dragging -----------------------------------------------------------------
	let svg = $state<SVGSVGElement | null>(null);
	let dragging = $state<string | null>(null);
	let started: { x: number; y: number } | null = null;
	let captured = $state(false);
	/** Units of the drawing a pointer must travel before a press becomes a drag. */
	const DRAG_THRESHOLD = 5;

	function pointOf(event: PointerEvent): { x: number; y: number } | null {
		const matrix = svg?.getScreenCTM();
		if (!matrix) return null;
		const point = new DOMPoint(event.clientX, event.clientY).matrixTransform(matrix.inverse());
		return { x: point.x, y: point.y };
	}

	function onpointerdown(event: PointerEvent) {
		if (!editing || event.button !== 0) return;
		const node = (event.target as Element | null)?.closest('[data-node-id]');
		const id = node?.getAttribute('data-node-id');
		if (!id || !at.has(id)) return;
		dragging = id;
		started = pointOf(event);
		captured = false;
	}

	function onpointermove(event: PointerEvent) {
		if (dragging === null || !started) return;
		const point = pointOf(event);
		if (!point) return;
		if (!captured) {
			if (Math.hypot(point.x - started.x, point.y - started.y) < DRAG_THRESHOLD) return;
			// Captured only once it moves: a plain tap still reaches the node and selects it.
			svg?.setPointerCapture(event.pointerId);
			captured = true;
		}
		const fraction = toFraction(point, plan);
		onmove?.(dragging, fraction.x, fraction.y);
	}

	function endDrag(event: PointerEvent) {
		if (dragging === null) return;
		const wasDragged = captured;
		if (captured && svg?.hasPointerCapture(event.pointerId)) svg.releasePointerCapture(event.pointerId);
		dragging = null;
		started = null;
		captured = false;
		if (wasDragged) oncommit?.();
	}

	/** Arrow keys nudge the selected device: 1 % of the plan, 5 % with Shift. */
	function onkeydown(event: KeyboardEvent) {
		if (!editing || selected === null || event.ctrlKey || event.metaKey || event.altKey) return;
		const step = event.shiftKey ? 0.05 : 0.01;
		const dx = event.key === 'ArrowLeft' ? -step : event.key === 'ArrowRight' ? step : 0;
		const dy = event.key === 'ArrowUp' ? -step : event.key === 'ArrowDown' ? step : 0;
		if (dx === 0 && dy === 0) return;
		const current = placed.find((p) => p.node === selected);
		if (!current) return;
		event.preventDefault();
		const next = toFraction({ x: (current.x + dx) * plan.width, y: (current.y + dy) * plan.height }, plan);
		onmove?.(selected, next.x, next.y);
		oncommit?.();
	}

	const background = $derived(view.map.has_background ? withBase(networkMapBackgroundUrl(view.map.id, view.map.background_version)) : null);
</script>

<div class={fill ? 'flex h-full min-h-0 w-full flex-col' : 'w-full'}>
	<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<svg
		bind:this={svg}
		viewBox={`0 0 ${plan.width} ${plan.height}`}
		role="group"
		aria-label={m.netmap_canvas_label({ name: view.map.name })}
		class={`block rounded-[var(--radius-card)] border border-line bg-surface ${fill ? 'h-full min-h-0 w-full' : 'h-auto max-h-[78vh] w-full'} `}
		style:touch-action={editing ? 'none' : undefined}
		{onpointerdown}
		{onpointermove}
		onpointerup={endDrag}
		onpointercancel={endDrag}
		{onkeydown}
	>
		{#if background}
			<image href={background} x="0" y="0" width={plan.width} height={plan.height} preserveAspectRatio="none" />
			<!-- Dims the picture so the names stay readable over it, in light and dark. -->
			<rect x="0" y="0" width={plan.width} height={plan.height} class="fill-canvas" opacity="0.4" />
		{/if}
		{#if editing}
			<defs>
				<pattern id="netmap-grid" width={plan.width / 10} height={plan.height / 10} patternUnits="userSpaceOnUse">
					<path d={`M${plan.width / 10},0 L0,0 L0,${plan.height / 10}`} fill="none" class="stroke-line" stroke-width="1" />
				</pattern>
			</defs>
			<rect x="0" y="0" width={plan.width} height={plan.height} fill="url(#netmap-grid)" pointer-events="none" />
		{/if}
		<MapContent
			{layout}
			interactive={true}
			{selected}
			onselect={(id: string) => onselect?.(id)}
			dragging={dragging !== null && captured ? dragging : null}
			traffic={true}
			{selectedLink}
			onlink={linkPanel && !editing ? (key: string) => (selectedLink = selectedLink === key ? null : key) : undefined}
		/>
	</svg>

	{#if linkEdge && linkEdge.traffic}
		<div class="mt-3 rounded-[var(--radius-card)] border border-line bg-surface p-3">
			<div class="mb-2 flex items-center justify-between gap-2">
				<h3 class="min-w-0 truncate text-sm font-semibold text-ink">{nameOf(linkEdge.from)} <span class="text-ink-3" aria-hidden="true">↔</span> {nameOf(linkEdge.to)}</h3>
				<button type="button" class="inline-flex size-10 shrink-0 items-center justify-center rounded-lg text-ink-2 hover:bg-surface-2 hover:text-ink focus-visible:outline-2 focus-visible:outline-focus" aria-label={m.topology_traffic_close()} onclick={() => (selectedLink = null)}>
					<span aria-hidden="true">×</span>
				</button>
			</div>
			<LinkTraffic from={linkEdge.from} to={linkEdge.to} traffic={linkEdge.traffic} name={nameOf} stale={linkEdge.stale} fromPort={linkEdge.fromPort} toPort={linkEdge.toPort} />
		</div>
	{/if}
</div>
