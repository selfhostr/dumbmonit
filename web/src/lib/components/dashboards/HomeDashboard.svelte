<script lang="ts">
	/**
	 * A dashboard as the home page, in place of the Overview: its grid in read
	 * mode, a time range to look further back (not saved), a refresh every
	 * minute while the tab is visible, and a quiet way to the Overview, which
	 * stays one click away at `/overview`. Editing happens on the dashboard's
	 * own page.
	 */
	import { LayoutDashboard, Pencil, RefreshCw } from 'lucide-svelte';
	import { m } from '#lib/paraglide/messages.js';
	import type { Dashboard } from '#lib/api/dashboards.js';
	import { RANGES, REFRESH_MS } from '#lib/dashboards/widgets.js';
	import { Button, EmptyState, PageHeader } from '#lib/ui/index.js';
	import DashboardGrid from './DashboardGrid.svelte';
	import WidgetView from './WidgetView.svelte';
	import { RANGE_LABEL, widgetTitle } from './kinds.js';

	let { dashboard }: { dashboard: Dashboard } = $props();

	let viewRange = $state(3600);
	let tick = $state(0);
	// Each dashboard opens at its own saved range.
	$effect(() => {
		viewRange = dashboard.range_secs;
	});
	$effect(() => {
		const timer = setInterval(() => {
			if (document.visibilityState === 'visible') tick += 1;
		}, REFRESH_MS);
		return () => clearInterval(timer);
	});

	const rangeOptions = RANGES.map((value) => ({ value, label: RANGE_LABEL[value]() }));
	const ownerNote = $derived(dashboard.mine ? undefined : m.dashboards_shared_by({ owner: dashboard.owner }));
</script>

<PageHeader title={dashboard.name} description={ownerNote} reveal={false}>
	{#snippet actions()}
		<Button variant="ghost" href="/overview"><LayoutDashboard class="size-4" aria-hidden="true" />{m.misc_nav_overview()}</Button>
		<label class="sr-only" for="home-view-range">{m.dash_range()}</label>
		<select id="home-view-range" class="input w-auto" bind:value={viewRange}>
			{#each rangeOptions as option (option.value)}<option value={option.value}>{option.label}</option>{/each}
		</select>
		<Button variant="ghost" onclick={() => (tick += 1)} aria-label={m.dashboards_refresh()} title={m.dashboards_refresh()}>
			<RefreshCw class="size-4" aria-hidden="true" />
		</Button>
		{#if dashboard.can_edit}
			<Button href={`/dashboards/${dashboard.id}?edit=1`}><Pencil class="size-4" aria-hidden="true" />{m.dashboards_edit()}</Button>
		{/if}
	{/snippet}
</PageHeader>

{#if dashboard.widgets.length === 0}
	<EmptyState
		icon={LayoutDashboard}
		title={m.dashboards_blank_title()}
		description={dashboard.can_edit ? m.dashboards_blank_description() : m.dashboards_blank_readonly()}
	/>
{:else}
	<DashboardGrid widgets={dashboard.widgets} editing={false} titleOf={widgetTitle} onchange={() => {}} onedit={() => {}} onremove={() => {}}>
		{#snippet item(w)}
			<WidgetView widget={w} title={widgetTitle(w)} range={viewRange} {tick} />
		{/snippet}
	</DashboardGrid>
{/if}
