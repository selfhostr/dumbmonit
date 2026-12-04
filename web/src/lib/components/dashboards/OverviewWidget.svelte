<script lang="ts" module>
	/** When the panels last read again: one refresh per tick for all the panels of a page, not one each. */
	let refreshedAt = 0;
</script>

<script lang="ts">
	/**
	 * A panel of the Overview on a custom dashboard: the very component of the
	 * Overview page, told to leave its frame and title to the grid
	 * (`overview/dash/parts/bare.ts`). Its figures come from the same stores
	 * as on the Overview (one request for all the panels of a page, polled
	 * every minute), read with the viewer's own access: an account limited by
	 * its teams or clients sees only its monitors. "Refresh now" reads them
	 * again at once.
	 */
	import { untrack } from 'svelte';
	import type { OverviewKind } from '#lib/api/dashboards.js';
	import PigeonStatus from '#lib/components/shell/PigeonStatus.svelte';
	import KpiTiles from '#lib/components/overview/dash/widgets/KpiTiles.svelte';
	import ProblemsTable from '#lib/components/overview/dash/widgets/ProblemsTable.svelte';
	import ComingUpCard from '#lib/components/overview/dash/widgets/ComingUpCard.svelte';
	import SiteHealth from '#lib/components/overview/dash/widgets/SiteHealth.svelte';
	import ServicesCompact from '#lib/components/overview/dash/widgets/ServicesCompact.svelte';
	import RecentEvents from '#lib/components/overview/dash/widgets/RecentEvents.svelte';
	import { widgetsStore } from '#lib/components/overview/dash/widgets.svelte.js';
	import { setBare } from '#lib/components/overview/dash/parts/bare.js';
	import { alertsStore } from '#lib/stores/alerts.svelte.js';

	let { kind, tick }: { kind: OverviewKind; tick: number } = $props();

	setBare();

	// The status line reads only the app-wide store; the others need the widgets'.
	$effect(() => {
		if (kind === 'status_line') return;
		return untrack(() => widgetsStore.start());
	});

	// A later tick is "Refresh now" or the dashboard's minute: read again,
	// once for all the panels of the page.
	let seen = untrack(() => tick);
	$effect(() => {
		const next = tick;
		if (next === seen) return;
		seen = next;
		if (Date.now() - refreshedAt < 2000) return;
		refreshedAt = Date.now();
		untrack(() => {
			void alertsStore.refresh();
			void widgetsStore.refresh();
		});
	});
</script>

{#if kind === 'status_line'}
	<PigeonStatus panel />
{:else if kind === 'figures'}
	<KpiTiles />
{:else if kind === 'problems'}
	<ProblemsTable />
{:else if kind === 'upcoming'}
	<ComingUpCard />
{:else if kind === 'sites'}
	<SiteHealth />
{:else if kind === 'services'}
	<ServicesCompact />
{:else if kind === 'events'}
	<RecentEvents />
{/if}
