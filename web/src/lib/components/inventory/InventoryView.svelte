<script lang="ts">
	import { withBase } from '#lib/paths.js';
	/**
	 * Inventory: the hardware and software sheet of one device (`targetId`) or of
	 * the whole estate (no `targetId`): model, serial number, firmware, system,
	 * processors, memory, disks, packages, and the history of what changed.
	 * Search and category live here; the list pages through "Show more"; the
	 * history loads when it is first opened. Self-contained: own loads, own errors.
	 */
	import { Download, RefreshCw, Search } from 'lucide-svelte';
	import { m } from '#lib/paraglide/messages.js';
	import {
		getTargetInventory,
		getTargetInventoryChanges,
		inventoryExportUrl,
		listInventory,
		listInventoryChanges,
		refreshInventory
	} from '#lib/api/inventory.js';
	import type { InventoryChange, InventoryChangeKind, InventoryList, TargetId } from '#lib/api/index.js';
	import { auth } from '#lib/stores/auth.svelte.js';
	import { formatDateTime, formatRelative } from '#lib/format.js';
	import { Button, Disclosure, EmptyState, ErrorNotice, Plate, Skeleton } from '#lib/ui/index.js';
	import type { Tone } from '#lib/ui/index.js';

	interface Props {
		/** One device; absent: every device, with the monitor named on each row. */
		targetId?: TargetId;
	}
	let { targetId }: Props = $props();

	const FLEET_PAGE = 100;
	const FLEET_MAX = 1000;
	const HISTORY_ROWS = 100;

	let category = $state('');
	let search = $state('');
	/** `search` once typing paused: the text the lists are asked for. */
	let applied = $state('');
	let limit = $state(FLEET_PAGE);
	let list = $state<InventoryList | null>(null);
	let loaded = $state(false);
	let error = $state<unknown>(null);

	let historyOpen = $state(false);
	let changes = $state<InventoryChange[] | null>(null);
	let historyError = $state<unknown>(null);

	let refreshing = $state(false);
	let refreshNote = $state(false);

	const CATEGORY: Record<string, () => string> = {
		system: () => m.inventory_category_system(),
		firmware: () => m.inventory_category_firmware(),
		os: () => m.inventory_category_os(),
		cpu: () => m.inventory_category_cpu(),
		memory: () => m.inventory_category_memory(),
		disk: () => m.inventory_category_disk(),
		package: () => m.inventory_category_package()
	};
	const SOURCE: Record<string, () => string> = {
		agent: () => m.inventory_source_agent(),
		metrics: () => m.inventory_source_metrics(),
		probe: () => m.inventory_source_probe()
	};
	const KIND: Record<InventoryChangeKind, { word: () => string; tone: Tone }> = {
		added: { word: () => m.inventory_change_added(), tone: 'info' },
		removed: { word: () => m.inventory_change_removed(), tone: 'warning' },
		changed: { word: () => m.inventory_change_changed(), tone: 'advisory' }
	};
	const categoryLabel = (id: string) => CATEGORY[id]?.() ?? id;
	const sourceLabel = (id: string) => SOURCE[id]?.() ?? id;

	// A pause in typing, not every key, asks the server.
	$effect(() => {
		const text = search.trim();
		const timer = setTimeout(() => (applied = text), 250);
		return () => clearTimeout(timer);
	});

	// A new filter starts the list over.
	$effect(() => {
		void targetId;
		void category;
		void applied;
		limit = FLEET_PAGE;
	});

	$effect(() => {
		const id = targetId;
		const filters = { category: category || undefined, q: applied || undefined };
		const rows = id === undefined ? limit : undefined;
		const controller = new AbortController();
		void (async () => {
			try {
				const result =
					id === undefined
						? await listInventory({ ...filters, limit: rows }, controller.signal)
						: await getTargetInventory(id, filters, controller.signal);
				list = result;
				error = null;
			} catch (cause) {
				if (!controller.signal.aborted) error = cause;
			} finally {
				if (!controller.signal.aborted) loaded = true;
			}
		})();
		return () => controller.abort();
	});

	// The history is read once the section is opened, and again for each filter.
	$effect(() => {
		if (!historyOpen) return;
		const id = targetId;
		const filters = { category: category || undefined, q: applied || undefined, limit: HISTORY_ROWS };
		const controller = new AbortController();
		void (async () => {
			try {
				const result =
					id === undefined
						? await listInventoryChanges(filters, controller.signal)
						: await getTargetInventoryChanges(id, filters, controller.signal);
				changes = result.changes;
				historyError = null;
			} catch (cause) {
				if (!controller.signal.aborted) historyError = cause;
			}
		})();
		return () => controller.abort();
	});

	async function readNow(): Promise<void> {
		refreshing = true;
		try {
			await refreshInventory();
			refreshNote = true;
		} catch (cause) {
			error = cause;
		} finally {
			refreshing = false;
		}
	}

	const items = $derived(list?.items ?? []);
	const total = $derived(list?.total ?? 0);
	const categories = $derived(list?.categories ?? []);
	const allCount = $derived(categories.reduce((sum, c) => sum + c.count, 0));
	const filtered = $derived(category !== '' || applied !== '');
	const exportHref = $derived(withBase(inventoryExportUrl({ target: targetId, category: category || undefined, q: applied || undefined })));
	const canMore = $derived(targetId === undefined && items.length < total && limit < FLEET_MAX);
	const pill = (on: boolean) =>
		`inline-flex min-h-10 items-center gap-1.5 rounded-full border px-3 text-sm ${on ? 'border-ink bg-ink text-surface' : 'border-line text-ink-2 hover:text-ink'}`;
</script>

<div class="flex min-w-0 flex-col gap-4">
	<div class="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
		<label class="relative block min-w-0 grow sm:max-w-sm">
			<span class="sr-only">{m.inventory_search_label()}</span>
			<Search class="pointer-events-none absolute top-1/2 inset-s-2.5 size-4 -translate-y-1/2 text-ink-3" aria-hidden="true" />
			<input type="search" class="input !ps-8" placeholder={m.inventory_search_placeholder()} bind:value={search} autocomplete="off" />
		</label>
		<div class="flex flex-wrap items-center gap-x-4 gap-y-1">
			{#if list?.synced_at}
				<span class="text-[0.8125rem] text-ink-2" title={formatDateTime(list.synced_at)}>{m.inventory_updated({ when: formatRelative(list.synced_at) })}</span>
			{/if}
			{#if total > 0}
				<a class="inline-flex min-h-10 items-center gap-1.5 text-sm font-semibold text-ink underline decoration-line underline-offset-4 hover:decoration-ink" href={exportHref} download>
					<Download class="size-4" aria-hidden="true" />
					{m.inventory_export_csv()}
				</a>
			{/if}
			{#if auth.isAdmin && targetId === undefined}
				<Button variant="secondary" onclick={readNow} loading={refreshing}>
					<RefreshCw class="size-4" aria-hidden="true" />
					{m.inventory_refresh()}
				</Button>
			{/if}
		</div>
	</div>
	{#if refreshNote}
		<p class="m-0 text-sm text-ink-2" role="status">{m.inventory_refresh_started()}</p>
	{/if}

	{#if categories.length > 0 || category !== ''}
		<div class="flex flex-wrap gap-2" role="group" aria-label={m.inventory_filter_label()}>
			<button type="button" class={pill(category === '')} aria-pressed={category === ''} onclick={() => (category = '')}>
				{m.inventory_category_all()}
				<span class="tnum text-[0.8125rem] opacity-70">{allCount}</span>
			</button>
			{#each categories as entry (entry.category)}
				<button type="button" class={pill(category === entry.category)} aria-pressed={category === entry.category} onclick={() => (category = entry.category)}>
					{categoryLabel(entry.category)}
					<span class="tnum text-[0.8125rem] opacity-70">{entry.count}</span>
				</button>
			{/each}
		</div>
	{/if}

	{#if error}
		<ErrorNotice {error} title={m.inventory_error_load()} />
	{:else if !loaded}
		<div class="grid gap-2" aria-busy="true">
			<Skeleton class="h-14 w-full rounded-[var(--radius-card)]" rows={3} />
		</div>
	{:else if items.length === 0}
		<EmptyState title={filtered ? m.inventory_no_match() : m.inventory_empty_title()} description={filtered ? undefined : m.inventory_empty_description()} compact />
	{:else}
		<ul class="m-0 list-none divide-y divide-line overflow-hidden rounded-[var(--radius-card)] border border-line bg-surface p-0">
			{#each items as item (`${item.target_id}\u0000${item.source}\u0000${item.category}\u0000${item.key}`)}
				<li class="grid gap-x-4 gap-y-0.5 px-4 py-2.5 sm:grid-cols-[minmax(0,14rem)_minmax(0,1fr)]">
					<div class="min-w-0">
						{#if targetId === undefined}
							<a href={withBase(`/targets/${item.target_id}`)} class="inline-flex min-h-10 items-center text-[0.8125rem] font-semibold text-ink hover:underline sm:min-h-0">{item.target_name}</a>
						{/if}
						<p class="m-0 text-sm font-semibold text-ink [overflow-wrap:anywhere]">{item.label}</p>
					</div>
					<div class="min-w-0">
						<p class="m-0 font-mono text-sm text-ink [overflow-wrap:anywhere]">{item.value}</p>
						<p class="m-0 text-[0.8125rem] text-ink-2">
							{categoryLabel(item.category)} · {sourceLabel(item.source)} · {m.inventory_since({ date: formatDateTime(item.changed_at) })}
						</p>
					</div>
				</li>
			{/each}
		</ul>
		{#if canMore}
			<div class="flex flex-wrap items-center gap-3">
				<span class="text-sm text-ink-2">{m.inventory_showing({ shown: items.length, total })}</span>
				<Button variant="secondary" onclick={() => (limit = Math.min(limit + FLEET_PAGE * 2, FLEET_MAX))}>{m.inventory_more()}</Button>
			</div>
		{/if}
	{/if}

	<Disclosure title={m.inventory_history_title()} bind:open={historyOpen}>
		<div>
			{#if historyError}
				<ErrorNotice error={historyError} title={m.inventory_error_load()} />
			{:else if changes === null}
				<Skeleton class="h-10 w-full" rows={2} />
			{:else if changes.length === 0}
				<p class="m-0 text-sm text-ink-2">{m.inventory_history_empty()}</p>
			{:else}
				<ul class="m-0 list-none divide-y divide-line p-0">
					{#each changes as change (change.id)}
						<li class="flex flex-wrap items-start gap-x-3 gap-y-1 py-2.5 text-sm">
							<Plate tone={KIND[change.kind]?.tone ?? 'ghost'}>{KIND[change.kind]?.word() ?? change.kind}</Plate>
							<div class="min-w-0 grow basis-60">
								<p class="m-0 text-ink [overflow-wrap:anywhere]">
									{#if targetId === undefined}
										<a href={withBase(`/targets/${change.target_id}`)} class="font-semibold hover:underline">{change.target_name}</a> ·
									{/if}
									<span class="font-semibold">{change.label}</span>
								</p>
								{#if change.old_value !== null && change.new_value !== null}
									<p class="m-0 font-mono text-[0.8125rem] text-ink-2 [overflow-wrap:anywhere]">{m.inventory_change_from_to({ from: change.old_value, to: change.new_value })}</p>
								{:else if change.new_value !== null}
									<p class="m-0 font-mono text-[0.8125rem] text-ink-2 [overflow-wrap:anywhere]">{change.new_value}</p>
								{:else if change.old_value !== null}
									<p class="m-0 font-mono text-[0.8125rem] text-ink-2 [overflow-wrap:anywhere]">{change.old_value}</p>
								{/if}
							</div>
							<span class="text-[0.8125rem] text-ink-2" title={formatDateTime(change.at)}>{categoryLabel(change.category)} · {formatRelative(change.at)}</span>
						</li>
					{/each}
				</ul>
			{/if}
		</div>
	</Disclosure>
</div>
