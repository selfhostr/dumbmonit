<script lang="ts">
	import { docTitle } from '#lib/stores/page-title.svelte.js';
	/**
	 * Dashboards: the account's own, then those other accounts share. A new
	 * one starts empty and opens in edit mode; an imported file (exported from
	 * any DumbMonit) becomes a private copy, renamed if the name is taken.
	 */
	import { goto } from '#lib/navigation.js';
	import { withBase } from '#lib/paths.js';
	import { FileUp, LayoutDashboard, Plus } from 'lucide-svelte';
	import { m } from '#lib/paraglide/messages.js';
	import { createDashboard, listDashboards, type Dashboard } from '#lib/api/dashboards.js';
	import { MAX_NAME, freeName, parseImport } from '#lib/dashboards/widgets.js';
	import { Button, EmptyState, ErrorNotice, Field, PageHeader, Panel, Plate, Skeleton } from '#lib/ui/index.js';

	let dashboards = $state<Dashboard[] | null>(null);
	let loadError = $state<unknown>(null);
	let saveError = $state<unknown>(null);
	let importProblem = $state<string | null>(null);
	let busy = $state(false);
	let creating = $state(false);
	let newName = $state('');
	let fileInput = $state<HTMLInputElement | null>(null);

	$effect(() => {
		const controller = new AbortController();
		listDashboards(controller.signal)
			.then((rows) => {
				dashboards = rows;
				loadError = null;
			})
			.catch((cause) => {
				if (cause instanceof DOMException && cause.name === 'AbortError') return;
				loadError = cause;
			});
		return () => controller.abort();
	});

	const mine = $derived((dashboards ?? []).filter((d) => d.mine));
	const others = $derived((dashboards ?? []).filter((d) => !d.mine));

	function openCreate() {
		creating = !creating;
		saveError = null;
		importProblem = null;
	}

	async function create(event: SubmitEvent) {
		event.preventDefault();
		if (!newName.trim()) return;
		busy = true;
		saveError = null;
		try {
			const made = await createDashboard({ name: newName.trim(), shared: false, range_secs: 3600, widgets: [] });
			void goto(`/dashboards/${made.id}?edit=1`);
		} catch (cause) {
			saveError = cause;
		} finally {
			busy = false;
		}
	}

	async function importFile(event: Event) {
		const input = event.currentTarget as HTMLInputElement;
		const file = input.files?.[0];
		input.value = '';
		if (!file) return;
		importProblem = null;
		saveError = null;
		const payload = parseImport(await file.text());
		if (!payload) {
			importProblem = m.dashboards_import_invalid();
			return;
		}
		busy = true;
		try {
			const made = await createDashboard({ ...payload, name: freeName(payload.name, mine.map((d) => d.name)) });
			void goto(`/dashboards/${made.id}`);
		} catch (cause) {
			saveError = cause;
		} finally {
			busy = false;
		}
	}
</script>

<svelte:head><title>{docTitle(m.dashboards_title())}</title></svelte:head>

<PageHeader title={m.dashboards_title()} description={m.dashboards_description()}>
	{#snippet actions()}
		<Button onclick={() => fileInput?.click()} loading={busy && !creating}><FileUp class="size-4" aria-hidden="true" />{m.dashboards_import()}</Button>
		<Button variant="primary" onclick={openCreate} aria-expanded={creating}><Plus class="size-4" aria-hidden="true" />{m.dashboards_new()}</Button>
	{/snippet}
</PageHeader>

<input bind:this={fileInput} type="file" accept="application/json,.json" class="sr-only" tabindex="-1" aria-hidden="true" onchange={importFile} />

<div class="flex flex-col gap-4">
	{#if importProblem}<ErrorNotice error={null} title={importProblem} compact />{/if}
	{#if saveError && !creating}<ErrorNotice error={saveError} />{/if}

	{#if creating}
		<Panel title={m.dashboards_new()}>
			<form class="flex max-w-xl flex-col gap-4" onsubmit={create}>
				<Field label={m.dashboards_name()} for="dashboards-new-name">
					<!-- svelte-ignore a11y_autofocus -->
					<input id="dashboards-new-name" class="input" maxlength={MAX_NAME} required bind:value={newName} autocomplete="off" autofocus />
				</Field>
				{#if saveError}<ErrorNotice error={saveError} />{/if}
				<div class="flex flex-wrap gap-2">
					<Button type="submit" variant="primary" loading={busy}>{m.dashboards_create()}</Button>
					<Button onclick={() => (creating = false)}>{m.dashboards_cancel()}</Button>
				</div>
			</form>
		</Panel>
	{/if}

	{#if loadError}
		<ErrorNotice error={loadError} />
	{:else if dashboards === null}
		<Skeleton rows={3} class="h-12 w-full" />
	{:else if dashboards.length === 0}
		{#if !creating}
			<EmptyState
				icon={LayoutDashboard}
				title={m.dashboards_empty_title()}
				description={m.dashboards_empty_description()}
				primary={{ label: m.dashboards_new(), onclick: openCreate }}
				secondary={{ label: m.dashboards_import(), onclick: () => fileInput?.click() }}
			/>
		{/if}
	{:else}
		{#snippet rows(list: Dashboard[])}
			<ul class="flex flex-col divide-y divide-line">
				{#each list as d (d.id)}
					<li>
						<a href={withBase(`/dashboards/${d.id}`)} class="flex min-h-12 items-center gap-3 rounded-lg px-2 py-2 hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-signal">
							<LayoutDashboard class="size-4 shrink-0 text-ink-3" aria-hidden="true" />
							<span class="min-w-0 flex-1 truncate text-sm font-medium text-ink" dir="auto">{d.name}</span>
							{#if d.mine && d.shared}
								<Plate tone="info" label={m.dashboards_state_shared()} />
							{:else if !d.mine}
								<span class="shrink-0 truncate text-xs text-ink-2" dir="auto">{m.dashboards_shared_by({ owner: d.owner })}</span>
							{/if}
						</a>
					</li>
				{/each}
			</ul>
		{/snippet}
		{#if mine.length > 0}
			<Panel title={m.dashboards_yours()} padded={false}>
				<div class="px-2 py-2">{@render rows(mine)}</div>
			</Panel>
		{/if}
		{#if others.length > 0}
			<Panel title={m.dashboards_shared_with_you()} padded={false}>
				<div class="px-2 py-2">{@render rows(others)}</div>
			</Panel>
		{/if}
	{/if}
</div>
