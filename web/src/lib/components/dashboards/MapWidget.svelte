<script lang="ts">
	/**
	 * The locations on the map, one pin each with the state of its monitors,
	 * as on the Monitors map: same data (`GET /api/locations`), same verdict
	 * per pin (`#lib/map/aggregate`). A pin's tooltip says it in words; the
	 * full map and its list are one link away.
	 */
	import { withBase } from '#lib/paths.js';
	import { toApiError } from '#lib/api/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import { listLocations, getBasemap } from '#lib/api/locations.js';
	import type { Basemap, Locations, Target } from '#lib/api/index.js';
	import { displayState } from '#lib/format.js';
	import { alertsStore } from '#lib/stores/alerts.svelte.js';
	import { pinCount, tally, verdict, type Verdict } from '#lib/map/aggregate.js';
	import { ErrorNotice, Skeleton } from '#lib/ui/index.js';
	import GeoMap from '#lib/components/geomap/GeoMap.svelte';
	import type { WorldPin } from '#lib/components/worldmap/WorldMap.svelte';

	let { tick }: { tick: number } = $props();

	let data = $state<Locations | null>(null);
	let basemap = $state<Basemap>({ mode: 'offline', url: '', attribution: '' });
	let error = $state<unknown>(null);

	$effect(() => {
		void tick;
		const controller = new AbortController();
		Promise.all([listLocations(controller.signal), getBasemap(controller.signal)])
			.then(([locations, background]) => {
				data = locations;
				basemap = background;
				error = null;
			})
			.catch((cause) => {
				if (cause instanceof DOMException && cause.name === 'AbortError') return;
				error = cause;
			});
		return () => controller.abort();
	});

	const targets = $derived(new Map(alertsStore.targets.map((t) => [t.id, t])));

	const VERDICT: Record<Verdict, () => string> = {
		down: () => m.worldmap_verdict_down(),
		warn: () => m.worldmap_verdict_warn(),
		ok: () => m.worldmap_verdict_ok(),
		idle: () => m.worldmap_verdict_idle(),
		empty: () => m.worldmap_verdict_empty()
	};

	const pins = $derived<WorldPin[]>(
		(data?.locations ?? []).map((location) => {
			const states = location.members
				.map((member) => targets.get(member.target_id))
				.filter((target): target is Target => target !== undefined)
				.map((target) => displayState(target, alertsStore.probes.get(target.id)));
			const t = tally(states);
			const v = verdict(t);
			return {
				id: String(location.id),
				latitude: location.latitude,
				longitude: location.longitude,
				name: location.name,
				verdict: v,
				count: t.total > 0 ? pinCount(t) : '',
				label: m.worldmap_pin_label({ name: location.name, verdict: VERDICT[v](), monitors: m.worldmap_monitors({ count: t.total }) })
			};
		})
	);
</script>

{#if error && !data}
	<ErrorNotice {error} title={toApiError(error).message} compact />
{:else if !data}
	<Skeleton class="h-full min-h-40 w-full" />
{:else if data.locations.length === 0}
	<p class="text-sm text-ink-2">{m.dashboards_map_empty()}</p>
{:else}
	<div class="flex h-full min-h-40 flex-col gap-2">
		<GeoMap {pins} {basemap} cluster listPins={false} label={m.dashboards_map_label()} class="min-h-40 flex-1" />
		<a href={withBase('/targets?tab=map')} class="inline-flex min-h-10 items-center self-start text-sm text-ink-2 underline decoration-dotted underline-offset-4 hover:text-ink">{m.dashboards_map_open()}</a>
	</div>
{/if}
