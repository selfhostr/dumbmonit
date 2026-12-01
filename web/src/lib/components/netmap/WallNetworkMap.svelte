<script lang="ts">
	/**
	 * A drawn network map on the wall (`/wall?map=<id>`): the plan fills the
	 * screen, the devices coloured by state with their badge and caption, the
	 * links by load with the rate written on the busy ones, and one line on top
	 * that says whether anything is down. Read-only: it needs only what the
	 * wall account may read (the map's view and background, the devices and
	 * alerts the wall already polls), and refreshes itself every 30 seconds.
	 */
	import { m } from '#lib/paraglide/messages.js';
	import { page } from '$app/state';
	import { goto } from '#lib/navigation.js';
	import { auth } from '#lib/stores/auth.svelte.js';
	import { alertsStore } from '#lib/stores/alerts.svelte.js';
	import { displayState, formatRelative } from '#lib/format.js';
	import { startPolling } from '#lib/poll.js';
	import { getNetworkMapView, type NetworkMapView } from '#lib/api/index.js';
	import { Button, ErrorNotice, Skeleton } from '#lib/ui/index.js';
	import { useWakeLock } from '#lib/components/wall/wallOutdoor.svelte.js';
	import WallSignOut from '#lib/components/wall/WallSignOut.svelte';
	import NetworkMapCanvas from './NetworkMapCanvas.svelte';
	import { ArrowLeft } from 'lucide-svelte';

	interface Props {
		id: number;
	}

	let { id }: Props = $props();

	let view = $state<NetworkMapView | null>(null);
	let failure = $state<unknown>(null);
	let checked = $state<Date | null>(null);
	let now = $state(new Date());

	$effect(() => {
		const timer = setInterval(() => (now = new Date()), 1000);
		return () => clearInterval(timer);
	});

	useWakeLock();

	$effect(() => {
		const wanted = id;
		view = null;
		failure = null;
		return startPolling(async (signal) => {
			try {
				const next = await getNetworkMapView(wanted, signal);
				view = next;
				failure = null;
				checked = new Date();
			} catch (error) {
				if (signal.aborted) return;
				failure = error;
				return false;
			}
		}, 30_000);
	});

	const targets = $derived(new Map(alertsStore.targets.map((t) => [t.id, t])));
	/** Devices of the map that are down or unreachable right now. */
	const down = $derived.by(() => {
		let count = 0;
		for (const node of view?.nodes ?? []) {
			const target = node.target_id !== null ? targets.get(node.target_id) : undefined;
			if (!target) continue;
			const state = displayState(target, alertsStore.probes.get(target.id));
			if (state === 'offline' || state === 'down') count++;
		}
		return count;
	});

	const updated = $derived.by(() => {
		if (!checked) return m.wall_updated_waiting();
		const seconds = Math.max(0, Math.round((now.getTime() - checked.getTime()) / 1000));
		return seconds < 90 ? m.wall_updated_seconds({ seconds }) : m.wall_updated_relative({ when: formatRelative(checked) });
	});

	const wallAccount = $derived(auth.isWall);
	/** Where Back and Escape lead: the map tab it was opened from, or the wall. */
	const back = $derived(page.url.searchParams.get('from') === 'map' ? '/targets?tab=map&view=drawn' : '/wall');

	function onkeydown(event: KeyboardEvent) {
		if (event.key === 'Escape' && !wallAccount) {
			event.preventDefault();
			void goto(back);
		}
	}

</script>

<svelte:head><title>{view?.map.name ?? m.wall_page_title()}</title></svelte:head>
<svelte:window {onkeydown} />

<div class="fixed inset-0 z-[60] box-border flex flex-col gap-3 bg-canvas p-3 pt-[max(0.75rem,var(--safe-top))] pb-[max(0.75rem,var(--safe-bottom))] text-ink sm:p-5">
	<header class="flex flex-wrap items-center gap-x-4 gap-y-2">
		<div class="min-w-0 flex-1">
			<h1 class="truncate text-xl font-bold sm:text-2xl">{view?.map.name ?? ''}</h1>
			{#if view}
				<p class={`text-sm font-semibold ${down > 0 ? 'text-warning-ink' : 'text-ink-2'}`} aria-live="polite">
					{down > 0 ? m.netmap_wall_down({ count: down }) : m.netmap_wall_ok()}
				</p>
			{/if}
		</div>
		<p class="text-sm tabular-nums text-ink-2" aria-live="off">{updated}</p>
		<div class="flex items-center gap-1">
			<Button variant="ghost" size="sm" href={back} class="min-h-10">
				<ArrowLeft class="size-4" aria-hidden="true" />
				{m.netmap_wall_back()}
			</Button>
			{#if wallAccount}
				<WallSignOut />
			{/if}
		</div>
	</header>

	<main class="min-h-0 flex-1">
		{#if failure && !view}
			<ErrorNotice error={failure} title={m.netmap_err_view()} />
		{:else if !view}
			<Skeleton class="h-full w-full rounded-[var(--radius-card)]" />
		{:else}
			<NetworkMapCanvas {view} placed={view.placed} fill linkPanel={false} />
		{/if}
	</main>
</div>
