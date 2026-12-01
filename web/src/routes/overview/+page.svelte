<script lang="ts">
	import { docTitle } from '#lib/stores/page-title.svelte.js';
	/**
	 * The Overview, always, whatever the home page shows: the way back to it
	 * when a dashboard has taken its place at `/`. Accounts limited by their
	 * teams have none (the layout sends them to their devices).
	 */
	import { m } from '#lib/paraglide/messages.js';
	import EnterpriseOverview from '#lib/components/enterprise/EnterpriseOverview.svelte';
</script>

<svelte:head><title>{docTitle(m.overview_page_title())}</title></svelte:head>

<EnterpriseOverview />
