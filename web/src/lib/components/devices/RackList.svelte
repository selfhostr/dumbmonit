<script lang="ts">
	import { m } from '#lib/paraglide/messages.js';
	/**
	 * The rack itself, in one of two layouts (`view.ts`): one dense line each
	 * with children indented under their parent, or plain tiles in a grid.
	 * Ordering lives in `rack.ts`; which sub-monitors are folded inside their
	 * parent is decided by the page (`nesting.ts`), this only draws the rows
	 * it is given and reports the disclosure (`ontoggle`).
	 *
	 * `reorder`, when given, makes the row itself the drag surface — no
	 * separate handle. Pointer-based (mouse and touch — HTML5 drag-and-drop
	 * does not work on touch): a mouse only starts a drag once the pointer has
	 * moved past a small threshold, so a plain click still opens the device; a
	 * touch needs a short hold first, so a tap or a page scroll still works.
	 * Keyboard reorder focuses the row itself (Space picks it up, arrows move
	 * it, Space/Enter drops it, Escape cancels). All the hit-testing and
	 * persistence lives one level up, in the page: this component only
	 * reports its rows' elements and forwards pointer/keyboard events, and
	 * draws the insertion line the page tells it to. The hit-testing is
	 * vertical, so the page only passes `reorder` to the compact layout.
	 *
	 * A long compact list is windowed (`windowing.ts`): only the rows near the
	 * viewport are in the DOM, at a fixed height, with padding standing in for
	 * the others. Rows keep `data-list-row`, so `j`/`k` walk them (the overscan
	 * is always drawn), and the checkboxes read the page's selection. While a
	 * row is dragged or picked up with the keyboard, every row is drawn: the
	 * reorder hit-tests their elements.
	 */
	import type { SecurityGrade, TargetId } from '#lib/api/index.js';
	import type { Serie } from '#lib/components/Chart.svelte';
	import type { TargetAlertCounts } from '#lib/alerts-attention.js';
	import CompactRow from './CompactRow.svelte';
	import { ROW_INTRINSIC } from './columns';
	import type { RiverCell } from '#lib/components/enterprise/fleet.js';
	import RackTile from './RackTile.svelte';
	import type { RowActionHandlers } from './RowActions.svelte';
	import type { RackRow } from './rack';
	import type { RackView } from './view';
	import { OVERSCAN_ROWS, ROW_REM, rowHeightPx, shouldWindow, visibleRange } from './windowing';

	export interface DropSlot {
		kind: 'row';
		id: TargetId;
		before: boolean;
	}

	export interface ReorderControls {
		/** Device currently being dragged (pointer or keyboard), if any. */
		dragging: TargetId | null;
		/** Device "picked up" with the keyboard, waiting for arrow keys. */
		pickedUp: TargetId | null;
		/** Where a drag would land, when it is over a row (not a folder header). */
		dropSlot: DropSlot | null;
		onRowPointerDown: (id: TargetId, event: PointerEvent) => void;
		onRowKeyDown: (id: TargetId, event: KeyboardEvent) => void;
		/** Swallows the click a pointer drag leaves in its wake, so it does not also open the device. */
		onRowClick: (id: TargetId, event: MouseEvent) => void;
		/** Reports a row's own element so the page can hit-test it while dragging. */
		registerRow: (id: TargetId, el: HTMLElement | null) => void;
	}

	/** Bulk-action selection: a checkbox per row, owned by the page. */
	export interface RowSelection {
		selected: Set<TargetId>;
		toggle: (id: TargetId) => void;
	}

	interface Props {
		rows: RackRow[];
		sparklines: Map<TargetId, Serie[]>;
		/** kind → human label, from the collectors list. */
		kindLabels: Map<string, string>;
		/** location id → name and code, for the site badge. */
		sites?: Map<number, { code: string; name: string }>;
		/**
		 * Show the site badge and the site column: off when the instance has
		 * fewer than two locations, or the list is already filtered to one site.
		 */
		showSite?: boolean;
		reorder?: ReorderControls | null;
		/** One dense line each (default) or tiles in a grid. */
		layout?: RackView;
		/** id → name, so a tile can say which unit it sits behind, and a sub-monitor drop its parent's name. */
		names?: Map<TargetId, string>;
		/** id → security grade, only for rated devices while the score is on. */
		security?: Map<TargetId, { grade: SecurityGrade | null; score: number | null }>;
		/** id → active alert counts, for the bell on each monitor. */
		alertCounts?: Map<TargetId, TargetAlertCounts>;
		/** When given (admins), every row carries a checkbox. */
		selection?: RowSelection | null;
		/** id → the last 24 hours, one cell per hour, for the availability bar. */
		river?: Map<TargetId, RiverCell[]>;
		/** Opens or closes a parent's sub-monitors; `open` is its current state. Compact layout only. */
		ontoggle?: ((id: TargetId, open: boolean) => void) | null;
		/** id → the free tags as chips, shown on the compact lines. */
		tags?: Map<TargetId, { label: string; title: string }[]>;
		/** Quick actions of each compact line (check now, enable, copy address). */
		rowActions?: RowActionHandlers | null;
	}

	let { rows, sparklines, kindLabels, sites = new Map(), showSite = true, reorder = null, layout = 'compact', names = new Map(), security = new Map(), alertCounts = new Map(), selection = null, river = new Map(), ontoggle = null, tags = new Map(), rowActions = null }: Props = $props();

	// --- Windowing (compact layout, long lists) -------------------------------
	const reordering = $derived(reorder !== null && (reorder.dragging !== null || reorder.pickedUp !== null));
	const windowed = $derived(shouldWindow(rows.length, layout === 'compact', reordering));
	let listEl = $state<HTMLOListElement | null>(null);
	/** Bumped on scroll, resize and layout changes: the window is read again. */
	let frame = $state(0);
	$effect(() => {
		if (!windowed) return;
		let raf = 0;
		const bump = () => {
			if (raf) return;
			raf = requestAnimationFrame(() => {
				raf = 0;
				frame += 1;
			});
		};
		window.addEventListener('scroll', bump, { passive: true });
		window.addEventListener('resize', bump);
		// A folder opened or closed above moves this list without any scroll.
		const observer = new ResizeObserver(bump);
		observer.observe(document.body);
		return () => {
			window.removeEventListener('scroll', bump);
			window.removeEventListener('resize', bump);
			observer.disconnect();
			if (raf) cancelAnimationFrame(raf);
		};
	});
	const range = $derived.by(() => {
		void frame;
		if (!windowed) return null;
		const rowHeight = rowHeightPx(parseFloat(getComputedStyle(document.documentElement).fontSize));
		return visibleRange({
			count: rows.length,
			rowHeight,
			// Before the list is laid out: as if it started at the top, a screenful only.
			listTop: listEl ? listEl.getBoundingClientRect().top : 0,
			viewportHeight: window.innerHeight,
			overscan: OVERSCAN_ROWS
		});
	});
	const drawn = $derived(range ? rows.slice(range.start, range.end) : rows);

	const LIST_CLASS: Record<RackView, string> = {
		compact: 'flex flex-col divide-y divide-line',
		tiles: 'grid grid-cols-[repeat(auto-fill,minmax(min(100%,15rem),1fr))] gap-3 max-sm:grid-cols-2 max-sm:gap-2'
	};
</script>

{#snippet list()}
<ol
	bind:this={listEl}
	class={LIST_CLASS[layout]}
	aria-label={m.devices_rack_aria()}
	style={range ? `padding-top: ${range.padTop}px; padding-bottom: ${range.padBottom}px;` : undefined}
>
	{#each drawn as row, index (row.target.id)}
		{@const id = row.target.id}
		{@const slot = reorder?.dropSlot?.id === id ? reorder.dropSlot : null}
		{@const isDragging = reorder?.dragging === id}
		{@const isPicked = reorder?.pickedUp === id}
		{#snippet unit()}
			{#if layout === 'compact'}
				<CompactRow
					target={row.target}
					state={row.state}
					kindLabel={kindLabels.get(row.target.kind)}
					site={showSite && row.target.location_id != null ? (sites.get(row.target.location_id) ?? null) : null}
					siteColumn={showSite}
					depth={row.depth}
					parentName={row.target.parent_id !== null ? (names.get(row.target.parent_id) ?? null) : null}
					shadowed={row.shadowed}
					security={security.get(row.target.id) ?? null}
					alerts={alertCounts.get(row.target.id)}
					river={river.get(row.target.id) ?? null}
					childCount={row.childCount ?? 0}
					trouble={row.trouble ?? 0}
					open={row.open ?? false}
					ontoggle={ontoggle ? () => ontoggle?.(id, row.open ?? false) : undefined}
					tags={tags.get(id) ?? []}
					actions={rowActions}
				/>
			{:else}
				<RackTile
					target={row.target}
					state={row.state}
					kindLabel={kindLabels.get(row.target.kind)}
					site={showSite && row.target.location_id != null ? (sites.get(row.target.location_id) ?? null) : null}
					sparkline={sparklines.get(row.target.id) ?? null}
					parentName={row.target.parent_id !== null ? (names.get(row.target.parent_id) ?? null) : null}
					shadowed={row.shadowed}
					security={security.get(row.target.id) ?? null}
					alerts={alertCounts.get(row.target.id)}
				/>
			{/if}
		{/snippet}
		<!--
			Compact lines off screen skip layout and paint (`content-visibility`),
			holding their last measured height: each line is its own size
			container, and with hundreds of devices laying them all out on load
			cost more than building them.
		-->
		<li
			data-list-row
			class={`relative flex min-w-0 items-stretch gap-1.5 first:rounded-t-[inherit] last:rounded-b-[inherit] ${layout === 'compact' ? `overflow-hidden [content-visibility:auto] ${ROW_INTRINSIC}` : ''}`}
			style={range ? `height: ${ROW_REM}rem;` : undefined}
			aria-posinset={range ? range.start + index + 1 : undefined}
			aria-setsize={range ? rows.length : undefined}
			{@attach (node) => {
				reorder?.registerRow(id, node);
				return () => reorder?.registerRow(id, null);
			}}
		>
			{#if slot?.before}
				<div class={`absolute inset-x-0 h-0.5 rounded-full bg-signal ${layout === 'compact' ? 'top-0' : '-top-[5px]'}`} aria-hidden="true"></div>
			{:else if slot && !slot.before}
				<div class={`absolute inset-x-0 h-0.5 rounded-full bg-signal ${layout === 'compact' ? 'bottom-0' : '-bottom-[5px]'}`} aria-hidden="true"></div>
			{/if}
			<!--
				The drag surface: a plain `<li>` cannot itself take an interactive
				role, so this inner wrapper (the row's only child — it fills it
				completely) is the thing that is focusable, draggable and clickable.
				Branched on `reorder` (rather than a computed role/tabindex) so
				each branch's accessibility attributes are static, literal values.
				The row's links are natively draggable: left alone, the browser
				starts its own drag of the link a few pixels in, cancels the
				pointer stream (`pointercancel`) and the row drag never begins.
			-->
			{#if selection}
				<label
					class={layout === 'tiles'
						? 'absolute -top-2 -inset-s-2 z-10 flex size-10 cursor-pointer items-center justify-center'
						: 'flex w-9 shrink-0 cursor-pointer items-center justify-center'}
				>
					<input
						type="checkbox"
						class="size-5 shrink-0 accent-[var(--c-signal)]"
						checked={selection.selected.has(id)}
						onchange={() => selection.toggle(id)}
						aria-label={m.devices_list_select_row({ name: row.target.name })}
					/>
				</label>
			{/if}
			{#if reorder}
				<div
					class={`min-w-0 flex-1 rounded-[inherit] ${isDragging ? 'opacity-40 cursor-grabbing [&_a]:cursor-grabbing' : 'cursor-grab [&_a]:cursor-grab'} ${isPicked ? 'ring-2 ring-signal ring-inset' : ''} ${layout === 'compact' ? '' : 'rounded-[var(--radius-card)]'}`}
					role="button"
					tabindex="0"
					aria-label={m.devices_rack_row_aria({ name: row.target.name })}
					aria-pressed={isPicked}
					onpointerdown={(e) => reorder.onRowPointerDown(id, e)}
					ondragstart={(e) => e.preventDefault()}
					onkeydown={(e) => reorder.onRowKeyDown(id, e)}
					onclick={(e) => reorder.onRowClick(id, e)}
				>
					{@render unit()}
				</div>
			{:else}
				<div class="min-w-0 flex-1">
					{@render unit()}
				</div>
			{/if}
		</li>
	{/each}
</ol>
{/snippet}

{#if layout === 'compact'}
	<!--
		One card of rows, no header line in it: the column names are drawn once
		over the whole list by the page (`ColumnHeader`), on the same grid.
	-->
	<div class="@container overflow-hidden rounded-[var(--radius-card)] border border-line bg-surface shadow-lift">
		{@render list()}
	</div>
{:else}
	{@render list()}
{/if}
