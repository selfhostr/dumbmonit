<script lang="ts">
	import { docTitle } from '#lib/stores/page-title.svelte.js';
	/**
	 * Status: what you publish. Pages (the public status pages and the
	 * announcements shown on them), Reports (scheduled reports, deadlines),
	 * SLA (the availability report of a period, administrators), SLOs
	 * (availability targets and their error budget) and Services (business
	 * services made of monitors). `/reports` and
	 * `/sla` forward to their tab; the page editor stays at `/status/<id>`.
	 */
	import { FileCheck, FileText, Gauge, Globe, Layers } from 'lucide-svelte';
	import { auth } from '#lib/stores/auth.svelte.js';
	import { featuresStore } from '#lib/stores/features.svelte.js';
	import ModuleOff from '#lib/components/shell/ModuleOff.svelte';
	import { m } from '#lib/paraglide/messages.js';
	import { PageHeader, Tabs, type TabItem } from '#lib/ui/index.js';
	import StatusPagesSection from '#lib/components/status/StatusPagesSection.svelte';
	import ReportsTab from '#lib/components/reports/ReportsTab.svelte';
	import SlaTab from '#lib/components/reports/SlaTab.svelte';
	import SloTab from '#lib/components/slo/SloTab.svelte';
	import BusinessTab from '#lib/components/business/BusinessTab.svelte';

	const tabs: TabItem[] = $derived([
		{ id: 'pages', label: m.status_tab_pages(), icon: Globe, hidden: !featuresStore.on('status_pages') },
		{ id: 'reports', label: m.reports_page_title(), icon: FileText, hidden: !featuresStore.on('sla_reports') },
		{
			id: 'sla',
			label: m.shell_nav_sla(),
			icon: FileCheck,
			hidden: !featuresStore.on('sla_reports') || !(auth.isAdmin || (auth.mspOn && (auth.msp?.clients.length ?? 0) > 0))
		},
		// Team-restricted accounts see the SLOs made of their own monitors.
		{ id: 'slo', label: m.status_tab_slos(), icon: Gauge, hidden: !featuresStore.on('slo') },
		// Not a module: a service is a monitor, and reads like one. Team-restricted accounts do not get it.
		{ id: 'services', label: m.status_tab_services(), icon: Layers, hidden: auth.scoped }
	]);
	// Each tab is an optional module (Settings → System → Modules); none on, nothing to show.
	const anyOn = $derived(tabs.some((tab) => !tab.hidden));
</script>

<svelte:head><title>{docTitle(m.status_heading())}</title></svelte:head>

{#if !anyOn}
	{#if featuresStore.loaded}<ModuleOff />{/if}
{:else}
<PageHeader title={m.status_heading()} />

<Tabs {tabs} label={m.status_tabs_label()}>
	{#snippet panel(id)}
		{#if id === 'reports'}
			<ReportsTab />
		{:else if id === 'sla'}
			<SlaTab />
		{:else if id === 'slo'}
			<SloTab />
		{:else if id === 'services'}
			<BusinessTab />
		{:else}
			<StatusPagesSection />
		{/if}
	{/snippet}
</Tabs>
{/if}
