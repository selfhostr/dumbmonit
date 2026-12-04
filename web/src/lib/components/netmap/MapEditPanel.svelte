<script lang="ts">
	/**
	 * What an administrator changes on a drawn map: its name, which links are
	 * drawn, the background image, and which devices are on it. Moving a device
	 * is done on the canvas itself (drag, or arrow keys); the list here is the
	 * keyboard and touch way to select, add and remove one.
	 */
	import { untrack } from 'svelte';
	import { m } from '#lib/paraglide/messages.js';
	import KindIcon from '#lib/components/KindIcon.svelte';
	import Segmented from '#lib/components/devices/Segmented.svelte';
	import { Button, Confirm } from '#lib/ui/index.js';
	import type { NetworkMap, NetworkMapLinks, NetworkMapPlaced, TopologyNode } from '#lib/api/index.js';
	import { Image as ImageIcon, Plus, Trash2 } from 'lucide-svelte';

	interface Props {
		map: NetworkMap;
		/** Name and type of the devices placed on the map, by node id. */
		known: Map<string, { name: string; kind: string }>;
		draft: NetworkMapPlaced[];
		/** Placed nodes the topology no longer knows. */
		missing: string[];
		/** Topology nodes not on the map yet. */
		candidates: TopologyNode[];
		selected: string | null;
		busy: boolean;
		onselect: (id: string) => void;
		onrename: (name: string) => void;
		onlinks: (links: NetworkMapLinks) => void;
		onupload: (file: File) => void;
		onclearbackground: () => void;
		onadd: (ids: string[]) => void;
		onremove: (id: string) => void;
	}

	let { map, known, draft, missing, candidates, selected, busy, onselect, onrename, onlinks, onupload, onclearbackground, onadd, onremove }: Props = $props();

	let name = $state(untrack(() => map.name));
	// Another map picked, or renamed elsewhere: the field starts from its name again.
	$effect(() => {
		const current = map.name;
		untrack(() => (name = current));
	});

	let query = $state('');
	const found = $derived.by(() => {
		const text = query.trim().toLowerCase();
		if (!text) return [];
		return candidates.filter((n) => `${n.name} ${n.kind} ${n.site ?? ''}`.toLowerCase().includes(text)).slice(0, 8);
	});

	const LINKS = $derived([
		{ id: 'network' as const, label: m.netmap_links_network() },
		{ id: 'all' as const, label: m.netmap_links_all() }
	]);

	function pick(event: Event & { currentTarget: HTMLInputElement }) {
		const file = event.currentTarget.files?.[0];
		event.currentTarget.value = '';
		if (file) onupload(file);
	}

	const rows = $derived(draft.map((p) => ({ id: p.node, label: known.get(p.node)?.name ?? p.node, kind: known.get(p.node)?.kind ?? null })));
</script>

<section class="flex flex-col gap-4 rounded-[var(--radius-card)] border border-signal/40 bg-surface-2 p-3 sm:p-4" aria-label={m.netmap_edit_title()}>
	<div>
		<h3 class="text-sm font-semibold text-ink">{m.netmap_edit_title()}</h3>
		<p class="mt-1 text-xs text-ink-3">{m.netmap_edit_hint()}</p>
	</div>

	<form
		class="flex flex-col gap-1.5"
		onsubmit={(event) => {
			event.preventDefault();
			if (name.trim() && name.trim() !== map.name) onrename(name.trim());
		}}
	>
		<label for="netmap-name" class="text-xs font-semibold text-ink-2">{m.netmap_name_label()}</label>
		<div class="flex flex-wrap gap-2">
			<input id="netmap-name" class="input min-w-0 flex-1" maxlength="80" bind:value={name} />
			<Button type="submit" variant="secondary" disabled={busy || !name.trim() || name.trim() === map.name}>{m.netmap_name_save()}</Button>
		</div>
	</form>

	<div class="flex flex-col gap-1.5">
		<span class="text-xs font-semibold text-ink-2" id="netmap-links-label">{m.netmap_links_label()}</span>
		<Segmented options={LINKS} value={map.links} onchange={onlinks} label={m.netmap_links_label()} />
		<p class="text-xs text-ink-3">{map.links === 'network' ? m.netmap_links_network_help() : m.netmap_links_all_help()}</p>
	</div>

	<div class="flex flex-col gap-1.5">
		<span class="text-xs font-semibold text-ink-2">{m.netmap_background_label()}</span>
		<div class="flex flex-wrap gap-2">
			<label class="inline-flex min-h-10 cursor-pointer items-center gap-2 rounded-lg border border-line-strong bg-surface px-3 text-sm font-semibold text-ink hover:bg-surface-2 has-[:focus-visible]:outline-2 has-[:focus-visible]:outline-focus">
				<ImageIcon class="size-4" aria-hidden="true" />
				{map.has_background ? m.netmap_background_replace() : m.netmap_background_add()}
				<input type="file" class="sr-only" accept="image/png,image/jpeg,image/webp" disabled={busy} onchange={pick} />
			</label>
			{#if map.has_background}
				<Confirm variant="secondary" confirmLabel={m.netmap_background_remove_confirm()} disabled={busy} onconfirm={onclearbackground} class="min-h-10">{m.netmap_background_remove()}</Confirm>
			{/if}
		</div>
		<p class="text-xs text-ink-3">{m.netmap_background_help()}</p>
	</div>

	<div class="flex flex-col gap-2">
		<h4 class="text-xs font-semibold text-ink-2">{m.netmap_devices_title({ count: rows.length })}</h4>
		{#if rows.length === 0}
			<p class="text-sm text-ink-2">{m.netmap_devices_empty()}</p>
		{:else}
			<ul class="flex max-h-72 flex-col gap-1 overflow-y-auto pe-1" aria-label={m.netmap_devices_list()}>
				{#each rows as row (row.id)}
					<li class="flex items-center gap-1">
						<button
							type="button"
							class={`inline-flex min-h-10 min-w-0 flex-1 items-center gap-2 rounded-lg border px-2.5 text-start text-sm focus-visible:outline-2 focus-visible:outline-focus ${selected === row.id ? 'border-signal bg-surface font-semibold text-ink' : 'border-line bg-surface text-ink hover:border-line-strong'}`}
							aria-pressed={selected === row.id}
							onclick={() => onselect(row.id)}
						>
							{#if row.kind}<KindIcon kind={row.kind} class="size-3.5 shrink-0 text-ink-3" />{/if}
							<span class="min-w-0 flex-1 truncate">{row.label}</span>
						</button>
						<button
							type="button"
							class="inline-flex size-10 shrink-0 items-center justify-center rounded-lg text-ink-2 hover:bg-surface hover:text-ink focus-visible:outline-2 focus-visible:outline-focus disabled:opacity-50"
							aria-label={m.netmap_device_remove({ name: row.label })}
							title={m.netmap_device_remove({ name: row.label })}
							disabled={busy}
							onclick={() => onremove(row.id)}
						>
							<Trash2 class="size-4" aria-hidden="true" />
						</button>
					</li>
				{/each}
			</ul>
		{/if}
		{#if missing.length > 0}
			<p class="text-xs text-advisory-ink">{m.netmap_devices_missing({ count: missing.length })}</p>
		{/if}
	</div>

	<div class="flex flex-col gap-1.5">
		<label for="netmap-add" class="text-xs font-semibold text-ink-2">{m.netmap_add_label()}</label>
		<input id="netmap-add" class="input" type="search" autocomplete="off" bind:value={query} placeholder={m.netmap_add_placeholder()} />
		{#if query.trim() && found.length === 0}
			<p class="text-xs text-ink-3">{m.netmap_add_none()}</p>
		{:else if found.length > 0}
			<ul class="flex flex-col gap-1" aria-label={m.netmap_add_label()}>
				{#each found as node (node.id)}
					<li>
						<button
							type="button"
							class="inline-flex min-h-10 w-full items-center gap-2 rounded-lg border border-line bg-surface px-2.5 text-start text-sm text-ink hover:border-line-strong focus-visible:outline-2 focus-visible:outline-focus disabled:opacity-50"
							disabled={busy}
							onclick={() => {
								onadd([node.id]);
								query = '';
							}}
						>
							<Plus class="size-3.5 shrink-0 text-ink-3" aria-hidden="true" />
							<span class="min-w-0 flex-1 truncate">{node.name}</span>
							{#if node.site}<span class="shrink-0 truncate text-xs text-ink-3">{node.site}</span>{/if}
						</button>
					</li>
				{/each}
			</ul>
		{/if}
		{#if candidates.length > 0}
			<div>
				<Button variant="ghost" size="sm" disabled={busy} onclick={() => onadd(candidates.slice(0, 50).map((n) => n.id))}>{m.netmap_add_many({ count: Math.min(candidates.length, 50) })}</Button>
			</div>
		{/if}
	</div>
</section>
