<script lang="ts">
	/**
	 * Device page: the inventory sheet of this device, folded (the page is already
	 * long). The sheet is read only once the section is opened, so a device nobody
	 * inspects costs nothing. Fleet-wide view: Monitors › Inventory.
	 */
	import { m } from '#lib/paraglide/messages.js';
	import type { TargetId } from '#lib/api/index.js';
	import { Disclosure } from '#lib/ui/index.js';
	import InventoryView from './InventoryView.svelte';

	interface Props {
		targetId: TargetId;
	}
	let { targetId }: Props = $props();

	let open = $state(false);
</script>

<section class="mt-6" aria-labelledby="device-inventory">
	<Disclosure id="device-inventory" title={m.inventory_title()} bind:open>
		{#if open}
			{#key targetId}
				<InventoryView {targetId} />
			{/key}
		{/if}
	</Disclosure>
</section>
