<script lang="ts">
	import { docTitle } from '#lib/stores/page-title.svelte.js';
	/**
	 * Home: the Overview (see EnterpriseOverview), or the dashboard the account
	 * chose in its place, or the one an administrator set for every account
	 * (`homeStore`). The Overview itself stays at `/overview`. Nothing shows
	 * until the choice is read, so the Overview never flashes before the
	 * dashboard. An account limited by its teams has no Overview: without a
	 * dashboard of its own it goes on to its devices.
	 */
	import { m } from '#lib/paraglide/messages.js';
	import { goto } from '#lib/navigation.js';
	import { auth } from '#lib/stores/auth.svelte.js';
	import { homeStore } from '#lib/stores/home.svelte.js';
	import { Skeleton } from '#lib/ui/index.js';
	import EnterpriseOverview from '#lib/components/enterprise/EnterpriseOverview.svelte';
	import HomeDashboard from '#lib/components/dashboards/HomeDashboard.svelte';

	$effect(() => {
		const controller = new AbortController();
		void homeStore.load(controller.signal);
		return () => controller.abort();
	});

	const dashboard = $derived(homeStore.dashboard);
	$effect(() => {
		if (auth.scoped && homeStore.ready && !dashboard) void goto('/targets', { replace: true });
	});
</script>

<svelte:head><title>{docTitle(dashboard?.name ?? m.overview_page_title())}</title></svelte:head>

{#if dashboard}
	<HomeDashboard {dashboard} />
{:else if homeStore.ready && !auth.scoped}
	<EnterpriseOverview />
{:else}
	<div class="flex flex-col gap-3" aria-busy="true">
		<Skeleton class="h-[4.25rem] w-full" />
		<Skeleton class="h-64 w-full" />
	</div>
{/if}
