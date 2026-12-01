<script lang="ts">
	/**
	 * Monitors › Inventory: the hardware and software sheets of the whole estate,
	 * searchable by item or value (a serial number, a package) and filtered by
	 * category, with the history of changes and a CSV export.
	 */
	import { m } from '#lib/paraglide/messages.js';
	import InventoryView from '#lib/components/inventory/InventoryView.svelte';
</script>

<p class="mb-4 max-w-2xl text-sm text-ink-2 max-sm:hidden">{m.inventory_page_description()}</p>
<InventoryView />
