<script lang="ts">
	/**
	 * Wall mode: the room monitor, a picture (Paris and its pigeons by default,
	 * under the real sky and the network's weather) with the verdict, the clock,
	 * the problems and the monitors on top, and the fleet figures along the foot.
	 * `?map=<id>` shows one drawn network map full screen instead (Monitors, Map,
	 * Drawn). An optional module: off, a notice stands in its place.
	 */
	import { page } from '$app/state';
	import EnterpriseWall from '#lib/components/wall/EnterpriseWall.svelte';
	import WallNetworkMap from '#lib/components/netmap/WallNetworkMap.svelte';
	import ModuleOff from '#lib/components/shell/ModuleOff.svelte';
	import { featuresStore } from '#lib/stores/features.svelte.js';

	const mapId = $derived.by(() => {
		const id = Number(page.url.searchParams.get('map'));
		return Number.isInteger(id) && id > 0 ? id : null;
	});
</script>

{#if featuresStore.on('wall')}
	{#if mapId !== null}
		<WallNetworkMap id={mapId} />
	{:else}
		<EnterpriseWall />
	{/if}
{:else if featuresStore.loaded}
	<ModuleOff />
{/if}
