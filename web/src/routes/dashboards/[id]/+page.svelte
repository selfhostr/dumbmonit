<script lang="ts">
	import { docTitle } from '#lib/stores/page-title.svelte.js';
	/**
	 * One dashboard. Read mode: the grid, a time range to look further back
	 * (not saved), a refresh every minute while the tab is visible, the link to
	 * copy when it is shared, and the JSON export. Edit mode (its owner, or an
	 * administrator for a shared one): name, saved range and sharing, widgets
	 * to add (the Overview's panels among them), drag, resize, set up and
	 * remove, then one Save for all of it. Any dashboard the account can open
	 * can become its home page, shown at `/` instead of the Overview.
	 */
	import { untrack } from 'svelte';
	import { page } from '$app/state';
	import { goto } from '#lib/navigation.js';
	import { withBase } from '#lib/paths.js';
	import { copyText } from '#lib/clipboard.js';
	import { Check, Download, Gauge, House, Link, Pencil, Plus, RefreshCw, X } from 'lucide-svelte';
	import { m } from '#lib/paraglide/messages.js';
	import { deleteDashboard, getDashboard, updateDashboard, type Dashboard, type DashboardWidget, type WidgetKind } from '#lib/api/dashboards.js';
	import { getMetricsCatalog } from '#lib/api/metrics-catalog.js';
	import type { CatalogMetric } from '#lib/api/types.js';
	import { auth } from '#lib/stores/auth.svelte.js';
	import { compact, slotFor } from '#lib/dashboards/grid.js';
	import { DEFAULT_SIZE, MAX_NAME, MAX_WIDGETS, OVERVIEW_KINDS, RANGES, REFRESH_MS, SET_UP_KINDS, defaultConfig, exportFile, exportFileName, newWidgetId } from '#lib/dashboards/widgets.js';
	import { homeStore } from '#lib/stores/home.svelte.js';
	import { Button, Confirm, EmptyState, ErrorNotice, Field, PageHeader, Panel, Plate, Skeleton, Toggle } from '#lib/ui/index.js';
	import { KIND_ICON, KIND_LABEL, RANGE_LABEL, widgetTitle } from '#lib/components/dashboards/kinds.js';
	import DashboardGrid from '#lib/components/dashboards/DashboardGrid.svelte';
	import WidgetEditor from '#lib/components/dashboards/WidgetEditor.svelte';
	import WidgetView from '#lib/components/dashboards/WidgetView.svelte';

	/** The kinds set up by hand, then the Overview's panels. */
	const OWN_KINDS: WidgetKind[] = ['chart', 'stat', 'group', 'top', 'map'];

	const id = $derived(Number(page.params.id));

	let dashboard = $state<Dashboard | null>(null);
	let loadError = $state<unknown>(null);
	let saveError = $state<unknown>(null);
	let busy = $state(false);

	interface Draft {
		name: string;
		shared: boolean;
		range_secs: number;
		widgets: DashboardWidget[];
	}
	let editing = $state(false);
	let draft = $state<Draft>({ name: '', shared: false, range_secs: 3600, widgets: [] });
	let editingWidget = $state<string | null>(null);
	let catalog = $state<CatalogMetric[]>([]);

	let viewRange = $state(3600);
	let tick = $state(0);

	$effect(() => {
		const wanted = id;
		const controller = new AbortController();
		dashboard = null;
		loadError = null;
		getDashboard(wanted, controller.signal)
			.then((found) => {
				dashboard = found;
				viewRange = found.range_secs;
				// A new dashboard arrives here with `?edit=1`: straight to its empty grid.
				if (found.can_edit && untrack(() => page.url.searchParams.get('edit')) === '1') {
					startEditing(found);
					void goto(`/dashboards/${found.id}`, { replaceState: true, keepFocus: true, noScroll: true });
				}
			})
			.catch((cause) => {
				if (cause instanceof DOMException && cause.name === 'AbortError') return;
				loadError = cause;
			});
		return () => controller.abort();
	});

	// Read mode redraws every minute while the tab is visible; editing holds still.
	$effect(() => {
		if (editing || !dashboard) return;
		const timer = setInterval(() => {
			if (document.visibilityState === 'visible') tick += 1;
		}, REFRESH_MS);
		return () => clearInterval(timer);
	});

	const range = $derived(editing ? draft.range_secs : viewRange);
	const widgets = $derived(editing ? draft.widgets : (dashboard?.widgets ?? []));
	const link = $derived(dashboard ? `${location.origin}${withBase(`/dashboards/${dashboard.id}`)}` : '');
	const editedWidget = $derived(draft.widgets.find((w) => w.id === editingWidget) ?? null);
	const rangeOptions = RANGES.map((value) => ({ value, label: RANGE_LABEL[value]() }));

	const titleOf = widgetTitle;

	// Whether this dashboard is the account's home page.
	$effect(() => {
		const controller = new AbortController();
		void homeStore.load(controller.signal);
		return () => controller.abort();
	});
	const isHome = $derived(dashboard !== null && homeStore.dashboard?.id === dashboard.id);
	let homeBusy = $state(false);
	let homeError = $state<unknown>(null);
	async function makeHome() {
		if (!dashboard) return;
		homeBusy = true;
		homeError = null;
		try {
			await homeStore.choose('dashboard', dashboard.id);
		} catch (cause) {
			homeError = cause;
		} finally {
			homeBusy = false;
		}
	}

	function startEditing(from: Dashboard | null = dashboard) {
		if (!from) return;
		draft = {
			name: from.name,
			shared: from.shared,
			range_secs: from.range_secs,
			widgets: from.widgets.map((w) => ({ ...w, config: $state.snapshot(w.config) }))
		};
		editingWidget = null;
		saveError = null;
		editing = true;
		if (catalog.length === 0) {
			getMetricsCatalog()
				.then((found) => (catalog = found.metrics))
				.catch(() => {
					/* Completion helps; the queries work without it. */
				});
		}
	}

	function stopEditing() {
		editing = false;
		editingWidget = null;
		saveError = null;
	}

	async function save() {
		if (!dashboard) return;
		busy = true;
		saveError = null;
		try {
			const saved = await updateDashboard(dashboard.id, { ...$state.snapshot(draft), name: draft.name.trim() });
			dashboard = saved;
			viewRange = saved.range_secs;
			stopEditing();
		} catch (cause) {
			saveError = cause;
		} finally {
			busy = false;
		}
	}

	async function remove() {
		if (!dashboard) return;
		busy = true;
		try {
			await deleteDashboard(dashboard.id);
			void goto('/dashboards');
		} catch (cause) {
			saveError = cause;
		} finally {
			busy = false;
		}
	}

	function addWidget(kind: WidgetKind) {
		const size = DEFAULT_SIZE[kind];
		const widgetId = newWidgetId(draft.widgets.map((w) => w.id));
		const widget: DashboardWidget = { id: widgetId, type: kind, title: '', ...slotFor(draft.widgets), ...size, config: defaultConfig(kind) };
		draft.widgets = compact([...draft.widgets, widget]);
		// The map and the Overview's panels need no setting; the others open their editor at once.
		editingWidget = SET_UP_KINDS.includes(kind) ? widgetId : null;
	}

	function applyWidget(next: DashboardWidget) {
		draft.widgets = draft.widgets.map((w) => (w.id === next.id ? next : w));
		editingWidget = null;
	}

	function exportJson() {
		if (!dashboard) return;
		const blob = new Blob([exportFile(dashboard)], { type: 'application/json' });
		const url = URL.createObjectURL(blob);
		const a = document.createElement('a');
		a.href = url;
		a.download = exportFileName(dashboard.name);
		document.body.append(a);
		a.click();
		a.remove();
		setTimeout(() => URL.revokeObjectURL(url), 1000);
	}

	const ownerNote = $derived(dashboard && !dashboard.mine ? m.dashboards_shared_by({ owner: dashboard.owner }) : undefined);
</script>

<svelte:head><title>{docTitle(dashboard?.name ?? m.dashboards_title())}</title></svelte:head>

{#if loadError}
	<PageHeader title={m.dashboards_title()} back={{ href: '/dashboards', label: m.dashboards_title() }} reveal={false} />
	<ErrorNotice error={loadError} />
{:else if !dashboard}
	<Skeleton class="mb-4 h-10 w-64" />
	<Skeleton class="h-64 w-full" />
{:else}
	<PageHeader title={editing ? draft.name || dashboard.name : dashboard.name} description={ownerNote} back={{ href: '/dashboards', label: m.dashboards_title() }} reveal={false}>
		{#snippet actions()}
			{#if !editing}
				<label class="sr-only" for="dashboards-view-range">{m.dash_range()}</label>
				<select id="dashboards-view-range" class="input w-auto" bind:value={viewRange}>
					{#each rangeOptions as option (option.value)}<option value={option.value}>{option.label}</option>{/each}
				</select>
				<Button variant="ghost" onclick={() => (tick += 1)} aria-label={m.dashboards_refresh()} title={m.dashboards_refresh()}>
					<RefreshCw class="size-4" aria-hidden="true" />
				</Button>
				{#if isHome}
					<Plate tone="info" label={m.dashboards_home_yours()} />
				{:else}
					<Button onclick={makeHome} loading={homeBusy}><House class="size-4" aria-hidden="true" />{m.dashboards_home_make()}</Button>
				{/if}
				{#if dashboard.shared}
					<Button onclick={() => copyText(link)}><Link class="size-4" aria-hidden="true" />{m.dashboards_copy_link()}</Button>
				{/if}
				<Button onclick={exportJson} feedback><Download class="size-4" aria-hidden="true" />{m.dashboards_export()}</Button>
				{#if dashboard.can_edit}
					<Button variant="primary" onclick={() => startEditing()}><Pencil class="size-4" aria-hidden="true" />{m.dashboards_edit()}</Button>
				{/if}
			{/if}
		{/snippet}
	</PageHeader>

	<div class="flex flex-col gap-4">
		{#if homeError}<ErrorNotice error={homeError} compact />{/if}
		{#if editing}
			<Panel title={m.dashboards_settings_title()}>
				<div class="grid gap-4 sm:grid-cols-2">
					<Field label={m.dashboards_name()} for="dashboards-name">
						<input id="dashboards-name" class="input" maxlength={MAX_NAME} required bind:value={draft.name} autocomplete="off" />
					</Field>
					<Field label={m.dash_range()} for="dashboards-range">
						<select id="dashboards-range" class="input" bind:value={draft.range_secs}>
							{#each rangeOptions as option (option.value)}<option value={option.value}>{option.label}</option>{/each}
						</select>
					</Field>
					{#if dashboard.mine}
						<Field
							label={m.dashboards_shared_label()}
							for="dashboards-shared"
							help={auth.scoped ? m.dashboards_shared_scoped() : m.dashboards_shared_help()}
							inline
							class="sm:col-span-2"
						>
							<Toggle id="dashboards-shared" bind:checked={draft.shared} disabled={auth.scoped && !draft.shared} />
						</Field>
					{/if}
				</div>
			</Panel>

			{#snippet adders(label: string, kinds: readonly WidgetKind[])}
				<div class="flex flex-wrap items-center gap-2" role="group" aria-label={label}>
					<span class="text-sm font-medium text-ink-2" aria-hidden="true">{label}</span>
					{#each kinds as kind (kind)}
						{@const Icon = KIND_ICON[kind]}
						<Button size="sm" onclick={() => addWidget(kind)} disabled={draft.widgets.length >= MAX_WIDGETS}>
							<Plus class="size-4" aria-hidden="true" /><Icon class="size-4" aria-hidden="true" />{KIND_LABEL[kind]()}
						</Button>
					{/each}
				</div>
			{/snippet}
			<div class="flex flex-col gap-2">
				{@render adders(m.dashboards_add_label(), OWN_KINDS)}
				{@render adders(m.dashboards_add_overview_label(), OVERVIEW_KINDS)}
			</div>

			{#if editedWidget}
				{#key editedWidget.id}
					<WidgetEditor widget={editedWidget} {catalog} kindLabel={KIND_LABEL[editedWidget.type]()} onsave={applyWidget} oncancel={() => (editingWidget = null)} />
				{/key}
			{/if}
		{/if}

		{#if widgets.length === 0}
			<EmptyState
				icon={Gauge}
				title={m.dashboards_blank_title()}
				description={editing || dashboard.can_edit ? m.dashboards_blank_description() : m.dashboards_blank_readonly()}
				primary={dashboard.can_edit && !editing ? { label: m.dashboards_edit(), onclick: () => startEditing() } : undefined}
			/>
		{:else}
			<DashboardGrid
				{widgets}
				{editing}
				{titleOf}
				onchange={(next) => (draft.widgets = next)}
				onedit={(widgetId) => (editingWidget = widgetId)}
				onremove={(widgetId) => {
					draft.widgets = compact(draft.widgets.filter((w) => w.id !== widgetId));
					if (editingWidget === widgetId) editingWidget = null;
				}}
			>
				{#snippet item(w)}
					<WidgetView widget={w} title={titleOf(w)} {range} {tick} />
				{/snippet}
			</DashboardGrid>
		{/if}

		{#if editing}
			{#if saveError}<ErrorNotice error={saveError} />{/if}
			<div class="sticky bottom-[calc(var(--tabbar-h)+var(--safe-bottom)+0.75rem)] z-20 flex flex-wrap items-center gap-2 rounded-xl border border-line-strong bg-surface p-3 shadow-lift sm:bottom-3">
				<Button variant="primary" onclick={save} loading={busy} disabled={!draft.name.trim()}><Check class="size-4" aria-hidden="true" />{m.dashboards_save()}</Button>
				<Button onclick={stopEditing}><X class="size-4" aria-hidden="true" />{m.dashboards_cancel()}</Button>
				<span class="flex-1"></span>
				<Confirm confirmLabel={m.dashboards_delete_confirm()} onconfirm={remove} loading={busy}>{m.dashboards_delete()}</Confirm>
			</div>
		{/if}
	</div>
{/if}
