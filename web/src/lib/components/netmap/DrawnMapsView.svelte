<script lang="ts">
	/**
	 * Monitors › Map › Drawn — maps put together by hand: several named maps,
	 * each with devices dragged where the room, the rack or the building has
	 * them, and an optional background image (a floor plan, an architecture
	 * diagram). Links, their load and the state of each device are not drawn
	 * by hand: they come from the topology and the interface counters already
	 * collected, so the picture stays true.
	 *
	 * Everyone reads. Administrators create, edit (drag, add, remove, background,
	 * links drawn), export, import and delete. Positions save by themselves a
	 * moment after the last drag. The automatic map stays as it was, the default.
	 */
	import { onDestroy, tick, untrack } from 'svelte';
	import { page } from '$app/state';
	import { replaceState } from '$app/navigation';
	import { m } from '#lib/paraglide/messages.js';
	import { goto } from '#lib/navigation.js';
	import { auth } from '#lib/stores/auth.svelte.js';
	import { startPolling } from '#lib/poll.js';
	import {
		ApiError,
		createNetworkMap,
		deleteNetworkMap,
		deleteNetworkMapBackground,
		exportNetworkMap,
		getNetworkMapView,
		importNetworkMap,
		listNetworkMaps,
		updateNetworkMap,
		uploadNetworkMapBackground,
		type NetworkMap,
		type NetworkMapDocument,
		type NetworkMapLinks,
		type NetworkMapPlaced,
		type NetworkMapView,
		type TopologyNode,
		type TopologySource
	} from '#lib/api/index.js';
	import { getTopology } from '#lib/api/topology.js';
	import { Button, Confirm, EmptyState, ErrorNotice, Skeleton } from '#lib/ui/index.js';
	import Segmented from '#lib/components/devices/Segmented.svelte';
	import Legend from '#lib/components/topology/Legend.svelte';
	import TrafficLinks from '#lib/components/topology/TrafficLinks.svelte';
	import { buildGraph, layoutMap, type MapEdge, type MapNode, type PlacedEdge } from '#lib/components/topology/layout.js';
	import NetworkMapCanvas from './NetworkMapCanvas.svelte';
	import MapEditPanel from './MapEditPanel.svelte';
	import { fitToPlan, freeSpots, moved, planSize } from './model.js';
	import { Download, MapPinned, PencilRuler, Plus, Presentation, Upload } from 'lucide-svelte';

	/** The server keeps at most this many devices on a map. */
	const MAX_NODES = 500;
	/** The server refuses a background above this size. */
	const MAX_BACKGROUND_BYTES = 2 * 1024 * 1024;
	/** Quiet time after the last drag before the positions are saved. */
	const SAVE_DELAY_MS = 400;

	type Seed = 'empty' | 'cabled' | 'all';

	let maps = $state<NetworkMap[] | null>(null);
	let listError = $state<unknown>(null);
	let selectedId = $state<number | null>(null);
	let view = $state<NetworkMapView | null>(null);
	let viewError = $state<unknown>(null);
	let actionError = $state<unknown>(null);
	let notice = $state<string | null>(null);
	let busy = $state(false);

	// --- The list of maps -----------------------------------------------------------
	async function loadList(signal?: AbortSignal) {
		try {
			maps = await listNetworkMaps(signal);
			listError = null;
			const asked = Number(page.url.searchParams.get('map'));
			const held = selectedId;
			if (held === null || !maps.some((map) => map.id === held)) {
				const next = maps.find((map) => map.id === asked) ?? maps[0] ?? null;
				selectedId = next?.id ?? null;
			}
		} catch (error) {
			if (signal?.aborted) return;
			listError = error;
			return false;
		}
	}

	$effect(() => {
		const controller = new AbortController();
		void loadList(controller.signal);
		return () => controller.abort();
	});

	function remember(id: number | null) {
		const url = new URL(page.url);
		if (id === null) url.searchParams.delete('map');
		else url.searchParams.set('map', String(id));
		replaceState(url, {});
	}

	function selectMap(id: number) {
		if (id === selectedId) return;
		void flush();
		selectedId = id;
		remember(id);
	}

	const current = $derived(maps?.find((map) => map.id === selectedId) ?? null);
	const isAdmin = $derived(auth.isAdmin);

	// --- The picture of the selected map ----------------------------------------------
	let editAfterLoad = false;

	async function loadView(id: number, signal?: AbortSignal) {
		try {
			const next = await getNetworkMapView(id, signal);
			if (selectedId !== id) return;
			view = next;
			viewError = null;
			// A map that was just created opens straight into editing.
			if (editAfterLoad) {
				editAfterLoad = false;
				void startEditing();
			}
		} catch (error) {
			if (signal?.aborted || selectedId !== id) return;
			if (error instanceof ApiError && error.status === 404) {
				// Deleted elsewhere: the list is read again and another map is picked.
				void loadList();
				return;
			}
			viewError = error;
			return false;
		}
	}

	$effect(() => {
		const id = selectedId;
		untrack(() => {
			view = null;
			viewError = null;
			editing = false;
			selectedNode = null;
		});
		if (id === null) return;
		return startPolling((signal) => loadView(id, signal), 60_000);
	});

	// --- Editing ------------------------------------------------------------------------
	let editing = $state(false);
	let draft = $state<NetworkMapPlaced[]>([]);
	let selectedNode = $state<string | null>(null);
	let candidates = $state<TopologyNode[]>([]);
	let saveState = $state<'idle' | 'pending' | 'saving' | 'saved'>('idle');
	let saveError = $state<unknown>(null);
	let saveTimer: ReturnType<typeof setTimeout> | undefined;
	/** Devices were added or removed: the view must be read again to draw them. */
	let needsReload = false;

	async function startEditing() {
		if (!view) return;
		draft = view.placed.map((p) => ({ ...p }));
		editing = true;
		selectedNode = null;
		saveState = 'idle';
		saveError = null;
		try {
			const topology = await getTopology();
			candidates = topology.nodes;
		} catch (error) {
			actionError = error;
		}
	}

	async function stopEditing() {
		await flush();
		editing = false;
		selectedNode = null;
		if (selectedId !== null && needsReload) await reloadView();
	}

	const onDraft = $derived(new Set(draft.map((p) => p.node)));
	const addable = $derived(candidates.filter((n) => !onDraft.has(n.id)));
	const known = $derived(new Map((view?.nodes ?? []).map((n) => [n.id, { name: n.name, kind: n.kind }])));

	function onmove(id: string, x: number, y: number) {
		draft = moved(draft, id, { x, y });
		saveState = 'pending';
		saveError = null;
	}

	function schedule() {
		clearTimeout(saveTimer);
		saveTimer = setTimeout(() => void save(), SAVE_DELAY_MS);
	}

	/** Writes the draft now, when something is waiting to be written. */
	async function flush() {
		if (saveState !== 'pending') return;
		clearTimeout(saveTimer);
		await save();
	}

	async function save() {
		const id = selectedId;
		if (id === null) return;
		saveState = 'saving';
		try {
			const saved = await updateNetworkMap(id, { nodes: draft });
			replaceSummary(saved);
			saveState = 'saved';
			saveError = null;
			if (needsReload) await reloadView();
		} catch (error) {
			saveError = error;
			saveState = 'pending';
			// What the server holds is what is on screen again.
			await reloadView();
			if (view) draft = view.placed.map((p) => ({ ...p }));
		}
	}

	async function reloadView() {
		const id = selectedId;
		if (id === null) return;
		needsReload = false;
		await loadView(id);
	}

	function replaceSummary(next: NetworkMap) {
		if (!maps) return;
		maps = maps.map((map) => (map.id === next.id ? { ...next } : map)).sort((a, b) => a.name.localeCompare(b.name));
	}

	async function add(ids: string[]) {
		const room = MAX_NODES - draft.length;
		const wanted = ids.filter((id) => !onDraft.has(id)).slice(0, Math.max(0, room));
		if (wanted.length === 0) return;
		const spots = freeSpots(draft, wanted.length);
		draft = [...draft, ...wanted.map((node, i) => ({ node, x: spots[i].x, y: spots[i].y }))];
		needsReload = true;
		saveState = 'pending';
		await flush();
	}

	async function remove(id: string) {
		draft = draft.filter((p) => p.node !== id);
		if (selectedNode === id) selectedNode = null;
		needsReload = true;
		saveState = 'pending';
		await flush();
	}

	onDestroy(() => {
		clearTimeout(saveTimer);
		if (saveState === 'pending') void save();
	});

	// --- Actions of the toolbar ---------------------------------------------------------
	async function run(action: () => Promise<void>) {
		busy = true;
		actionError = null;
		notice = null;
		try {
			await action();
		} catch (error) {
			actionError = error;
		} finally {
			busy = false;
		}
	}

	async function rename(name: string) {
		const id = selectedId;
		if (id === null) return;
		await run(async () => {
			replaceSummary(await updateNetworkMap(id, { name }));
			await reloadView();
		});
	}

	async function setLinks(links: NetworkMapLinks) {
		const id = selectedId;
		if (id === null || current?.links === links) return;
		await run(async () => {
			replaceSummary(await updateNetworkMap(id, { links }));
			await reloadView();
		});
	}

	/** Natural size of an image given as a `data:` URL. */
	function imageSize(url: string): Promise<{ width: number; height: number }> {
		return new Promise((resolve, reject) => {
			const image = new Image();
			image.onload = () => resolve({ width: image.naturalWidth, height: image.naturalHeight });
			image.onerror = () => reject(new Error(m.netmap_background_unreadable()));
			image.src = url;
		});
	}

	function readFile(file: File): Promise<string> {
		return new Promise((resolve, reject) => {
			const reader = new FileReader();
			reader.onload = () => resolve(String(reader.result));
			reader.onerror = () => reject(reader.error ?? new Error(m.netmap_background_unreadable()));
			reader.readAsDataURL(file);
		});
	}

	async function upload(file: File) {
		const id = selectedId;
		if (id === null) return;
		if (file.size > MAX_BACKGROUND_BYTES) {
			actionError = new Error(m.netmap_background_too_big());
			return;
		}
		await run(async () => {
			await flush();
			const data = await readFile(file);
			const size = await imageSize(data);
			replaceSummary(await uploadNetworkMapBackground(id, data, size.width, size.height));
			await reloadView();
		});
	}

	async function clearBackground() {
		const id = selectedId;
		if (id === null) return;
		await run(async () => {
			await deleteNetworkMapBackground(id);
			const fresh = await listNetworkMaps();
			const next = fresh.find((map) => map.id === id);
			if (next) replaceSummary(next);
			await reloadView();
		});
	}

	async function destroy() {
		const id = selectedId;
		if (id === null) return;
		await run(async () => {
			clearTimeout(saveTimer);
			saveState = 'idle';
			await deleteNetworkMap(id);
			maps = (maps ?? []).filter((map) => map.id !== id);
			selectedId = maps[0]?.id ?? null;
			remember(selectedId);
		});
	}

	// Export and import: a JSON file that names devices by type and address.
	function slug(text: string): string {
		return text.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '') || 'map';
	}

	async function download() {
		const map = current;
		if (!map) return;
		await run(async () => {
			const doc = await exportNetworkMap(map.id);
			const blob = new Blob([JSON.stringify(doc, null, 2)], { type: 'application/json' });
			const url = URL.createObjectURL(blob);
			const link = document.createElement('a');
			link.href = url;
			link.download = `dumbmonit-map-${slug(map.name)}.json`;
			document.body.append(link);
			link.click();
			link.remove();
			setTimeout(() => URL.revokeObjectURL(url), 10_000);
		});
	}

	async function importFile(event: Event & { currentTarget: HTMLInputElement }) {
		const file = event.currentTarget.files?.[0];
		event.currentTarget.value = '';
		if (!file) return;
		await run(async () => {
			let doc: NetworkMapDocument;
			try {
				doc = JSON.parse(await file.text()) as NetworkMapDocument;
			} catch {
				throw new Error(m.netmap_import_unreadable());
			}
			const result = await importNetworkMap(doc);
			await loadList();
			selectedId = result.map.id;
			remember(result.map.id);
			if (result.skipped > 0) notice = m.netmap_import_skipped({ count: result.skipped });
		});
	}

	// --- Creating a map -----------------------------------------------------------------
	let creating = $state(false);
	let newName = $state('');
	let seed = $state<Seed>('cabled');

	const SEEDS = $derived([
		{ id: 'cabled' as const, label: m.netmap_seed_cabled() },
		{ id: 'all' as const, label: m.netmap_seed_all() },
		{ id: 'empty' as const, label: m.netmap_seed_empty() }
	]);

	/**
	 * The devices to start from, placed as the automatic map places them and
	 * fitted to the plan: the starting point of a hand-drawn map, to be moved.
	 */
	async function seedNodes(kind: Seed): Promise<NetworkMapPlaced[]> {
		if (kind === 'empty') return [];
		const topology = await getTopology();
		const seen = new Set<string>();
		const all: MapNode[] = [];
		for (const n of topology.nodes) {
			if (seen.has(n.id)) continue;
			seen.add(n.id);
			all.push({ id: n.id, targetId: n.target_id, hostId: n.host_id, name: n.name, kind: n.kind, group: n.group_name, site: n.site, siteSource: n.site_source ?? null, subnet: n.subnet, state: 'unknown' });
		}
		const edges: MapEdge[] = topology.edges.map((e) => ({ from: e.from, to: e.to, source: e.source, origin: e.origin ?? 'deduced' }));
		let kept = all;
		if (kind === 'cabled') {
			const cabled = new Set<string>();
			for (const e of edges) {
				if (e.source === 'lldp' || e.source === 'l2' || e.source === 'manual') {
					cabled.add(e.from);
					cabled.add(e.to);
				}
			}
			kept = all.filter((n) => cabled.has(n.id));
		}
		kept = kept.slice(0, MAX_NODES);
		if (kept.length === 0) return [];
		const laid = layoutMap(buildGraph(kept, edges));
		return fitToPlan(
			laid.nodes.map((p) => ({ id: p.node.id, x: p.x, y: p.y })),
			planSize(1600, 900)
		);
	}

	async function create() {
		const name = newName.trim();
		if (!name) return;
		await run(async () => {
			const nodes = await seedNodes(seed);
			const created = await createNetworkMap({ name, links: 'network', nodes });
			maps = [...(maps ?? []), created].sort((a, b) => a.name.localeCompare(b.name));
			creating = false;
			newName = '';
			editAfterLoad = true;
			selectedId = created.id;
			remember(created.id);
		});
	}

	// --- What the canvas tells us --------------------------------------------------------
	let drawn = $state<PlacedEdge[]>([]);
	const sources = $derived(new Set(drawn.map((e) => e.source).filter((s): s is TopologySource => s !== 'wan')));
	function setDrawn(edges: PlacedEdge[]) {
		drawn = edges;
	}
	const corrected = $derived(drawn.some((e) => e.origin !== 'deduced'));
	const names = $derived(new Map((view?.nodes ?? []).map((n) => [n.id, n.name])));

	function open(id: string) {
		if (editing) {
			selectedNode = id;
			return;
		}
		const node = view?.nodes.find((n) => n.id === id);
		const target = node?.target_id ?? node?.host_id ?? null;
		if (target !== null && target !== undefined) void goto(`/targets/${target}`);
	}

	const savedText = $derived(
		saveState === 'saving' ? m.netmap_saving() : saveState === 'pending' ? m.netmap_unsaved() : saveState === 'saved' ? m.netmap_saved() : ''
	);

	let importInput = $state<HTMLInputElement | null>(null);
	// Focus lands on the new map's name field when a creation form opens.
	let nameField = $state<HTMLInputElement | null>(null);
	$effect(() => {
		if (creating) void tick().then(() => nameField?.focus());
	});
</script>

<div class="flex flex-col gap-3">
	{#if listError && !maps}
		<ErrorNotice error={listError} title={m.netmap_err_load()} onretry={() => void loadList()} />
	{:else if maps === null}
		<Skeleton class="h-[50vh] w-full rounded-[var(--radius-card)]" />
	{:else}
		<div class="flex flex-col gap-3 sm:flex-row sm:flex-wrap sm:items-end">
			{#if maps.length > 0}
				<div class="grid min-w-0 gap-1.5 sm:w-72">
					<label for="netmap-pick" class="text-xs font-semibold text-ink-2">{m.netmap_pick_label()}</label>
					<select id="netmap-pick" class="input" value={selectedId} onchange={(event) => selectMap(Number(event.currentTarget.value))}>
						{#each maps as map (map.id)}
							<option value={map.id}>{map.name}</option>
						{/each}
					</select>
				</div>
			{/if}
			<div class="flex flex-wrap items-center gap-2">
				{#if isAdmin}
					{#if current && !editing}
						<Button variant="primary" onclick={() => void startEditing()} disabled={!view || busy}>
							<PencilRuler class="size-4" aria-hidden="true" />
							{m.netmap_edit()}
						</Button>
					{:else if editing}
						<Button variant="primary" onclick={() => void stopEditing()} disabled={busy}>{m.netmap_done()}</Button>
					{/if}
					<Button variant="secondary" onclick={() => (creating = !creating)} disabled={busy}>
						<Plus class="size-4" aria-hidden="true" />
						{m.netmap_new()}
					</Button>
					<Button variant="secondary" onclick={() => importInput?.click()} disabled={busy}>
						<Upload class="size-4" aria-hidden="true" />
						{m.netmap_import()}
					</Button>
					<input bind:this={importInput} type="file" class="sr-only" accept="application/json,.json" tabindex="-1" aria-hidden="true" onchange={importFile} />
					{#if current}
						<Button variant="secondary" onclick={() => void download()} disabled={busy}>
							<Download class="size-4" aria-hidden="true" />
							{m.netmap_export()}
						</Button>
					{/if}
				{/if}
				{#if current}
					<Button variant="ghost" href={`/wall?map=${current.id}&from=map`}>
						<Presentation class="size-4" aria-hidden="true" />
						{m.netmap_wall()}
					</Button>
				{/if}
				{#if isAdmin && current}
					<Confirm confirmLabel={m.netmap_delete_confirm()} loading={busy} onconfirm={destroy} class="min-h-10">{m.netmap_delete()}</Confirm>
				{/if}
			</div>
		</div>

		{#if creating && isAdmin}
			<form
				class="flex flex-col gap-3 rounded-[var(--radius-card)] border border-line bg-surface-2 p-3 sm:p-4"
				onsubmit={(event) => {
					event.preventDefault();
					void create();
				}}
			>
				<div class="grid gap-1.5">
					<label for="netmap-new-name" class="text-xs font-semibold text-ink-2">{m.netmap_name_label()}</label>
					<input id="netmap-new-name" bind:this={nameField} class="input sm:max-w-sm" maxlength="80" required bind:value={newName} placeholder={m.netmap_name_placeholder()} />
				</div>
				<div class="grid gap-1.5">
					<span class="text-xs font-semibold text-ink-2">{m.netmap_seed_label()}</span>
					<Segmented options={SEEDS} value={seed} onchange={(value) => (seed = value)} label={m.netmap_seed_label()} />
					<p class="text-xs text-ink-3">{m.netmap_seed_help()}</p>
				</div>
				<div class="flex flex-wrap gap-2">
					<Button type="submit" variant="primary" loading={busy} disabled={!newName.trim()}>{m.netmap_create()}</Button>
					<Button variant="ghost" onclick={() => (creating = false)}>{m.netmap_cancel()}</Button>
				</div>
			</form>
		{/if}

		{#if actionError}
			<ErrorNotice error={actionError} title={m.netmap_err_action()} local={!(actionError instanceof ApiError)} />
		{/if}
		{#if notice}
			<p class="rounded-lg border border-line bg-surface-2 px-3 py-2 text-sm text-ink" role="status">{notice}</p>
		{/if}

		{#if maps.length === 0}
			<EmptyState icon={MapPinned} title={m.netmap_empty_title()} description={isAdmin ? m.netmap_empty_body() : m.netmap_empty_body_reader()}>
				{#snippet action()}
					{#if isAdmin}
						<Button variant="primary" onclick={() => (creating = true)}>{m.netmap_new()}</Button>
					{/if}
				{/snippet}
			</EmptyState>
		{:else if viewError && !view}
			<ErrorNotice error={viewError} title={m.netmap_err_view()} onretry={() => selectedId !== null && void loadView(selectedId)} />
		{:else if !view}
			<Skeleton class="h-[50vh] w-full rounded-[var(--radius-card)]" />
		{:else}
			<div class={editing ? 'grid gap-3 lg:grid-cols-[minmax(0,1fr)_22rem]' : ''}>
				<div class="flex min-w-0 flex-col gap-3">
					{#if view.placed.length === 0 && !editing}
						<EmptyState icon={MapPinned} title={m.netmap_blank_title()} description={isAdmin ? m.netmap_blank_body() : m.netmap_blank_body_reader()} compact />
					{/if}
					<NetworkMapCanvas
						{view}
						placed={editing ? draft : view.placed}
						{editing}
						selected={selectedNode}
						onselect={open}
						{onmove}
						oncommit={schedule}
						onedges={setDrawn}
					/>
					<div class="flex flex-wrap items-center gap-x-4 gap-y-1">
						<Legend {sources} traffic={drawn.some((e) => !!e.traffic)} {corrected} />
						{#if editing}
							<p class="text-sm text-ink-2" role="status" aria-live="polite">{savedText}</p>
						{/if}
						{#if !view.metrics_available}
							<p class="rounded-lg border border-advisory/40 bg-advisory-soft px-3 py-2 text-sm text-advisory-ink">{m.topology_metrics_missing()}</p>
						{/if}
					</div>
					{#if saveError}
						<ErrorNotice error={saveError} title={m.netmap_err_save()} />
					{/if}
					{#if !editing}
						<TrafficLinks edges={drawn} name={(id: string) => names.get(id) ?? id} />
					{/if}
				</div>
				{#if editing && current}
					<MapEditPanel
						map={current}
						{known}
						{draft}
						missing={view.missing}
						candidates={addable}
						selected={selectedNode}
						{busy}
						onselect={(id) => (selectedNode = id)}
						onrename={rename}
						onlinks={setLinks}
						onupload={upload}
						onclearbackground={clearBackground}
						onadd={(ids) => void add(ids)}
						onremove={(id) => void remove(id)}
					/>
				{/if}
			</div>
		{/if}
	{/if}
</div>
