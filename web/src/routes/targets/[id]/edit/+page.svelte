<script lang="ts">
	import { m } from '#lib/paraglide/messages.js';
	/**
	 * Edit a device. Same form as "Add", seeded from the saved target; the kind
	 * is fixed and shown as a stamp. Credentials start blank and are only sent
	 * when retyped — the server keeps the saved ones otherwise. A business
	 * service is edited with its own form (components, aggregation rule), the
	 * one of Status → Services: the generic form knows nothing of them.
	 */
	import { page } from '$app/state';
	import { goto } from '#lib/navigation.js';
	import { withBase } from '#lib/paths.js';
	import {
		getTarget,
		listBusinessServices,
		listCollectors,
		listTargets,
		normalizeCollector,
		type BusinessService,
		type CollectorInfo,
		type Target
	} from '#lib/api/index.js';
	import { ErrorNotice, PageHeader, Panel, Plate, Skeleton } from '#lib/ui/index.js';
	import TargetForm from '#lib/components/device-form/TargetForm.svelte';
	import SetupNotice from '#lib/components/device-form/SetupNotice.svelte';
	import KindIcon from '#lib/components/KindIcon.svelte';
	import ManagedNotice from '#lib/components/devices/ManagedNotice.svelte';
	import AgentSettings from '#lib/components/devices/agent/AgentSettings.svelte';
	import BusinessForm from '#lib/components/business/BusinessForm.svelte';
	import { auth } from '#lib/stores/auth.svelte.js';

	const id = $derived(Number(page.params.id));

	let target = $state<Target | null>(null);
	let collectors = $state<CollectorInfo[]>([]);
	let targets = $state<Target[]>([]);
	/** Every business service: the one this monitor carries, and the others to keep loops out. */
	let services = $state<BusinessService[]>([]);
	let loading = $state(true);
	let error = $state<unknown>(null);

	async function load(signal?: AbortSignal) {
		loading = true;
		error = null;
		try {
			// The collectors and the parent list are helpers: their failure must not
			// hide the device itself, which is what the user came to edit.
			const [loaded, kinds, all] = await Promise.all([
				getTarget(id, signal),
				listCollectors(signal).catch(() => [] as CollectorInfo[]),
				listTargets(signal).catch(() => [] as Target[])
			]);
			services = loaded.kind === 'business' ? await listBusinessServices(signal).catch(() => [] as BusinessService[]) : [];
			target = loaded;
			collectors = kinds;
			targets = all;
		} catch (cause) {
			if (cause instanceof DOMException && cause.name === 'AbortError') return;
			error = cause;
		} finally {
			loading = false;
		}
	}

	$effect(() => {
		const controller = new AbortController();
		void load(controller.signal);
		return () => controller.abort();
	});

	/** The device's kind as the server describes it, or a bare shell for an unknown one. */
	const collector = $derived.by(() => {
		if (!target) return null;
		const kind = target.kind;
		return collectors.find((c) => c.kind === kind) ?? normalizeCollector({ kind });
	});

	/** The business service this monitor carries, when it is one. */
	const business = $derived(target?.kind === 'business' ? (services.find((s) => s.target_id === id) ?? null) : null);
</script>

<svelte:head><title>{target ? m.deviceform_edit_page_title({ name: target.name }) : m.deviceform_edit_page_title_fallback()}</title></svelte:head>

<PageHeader
	title={target ? m.deviceform_edit_title({ name: target.name }) : m.deviceform_edit_title_fallback()}
	back={{ href: `/targets/${id}`, label: target?.name ?? m.deviceform_edit_back_fallback() }}
/>

{#if error}
	<ErrorNotice {error} title={m.deviceform_edit_load_error()} onretry={() => void load()} />
{:else if loading || !target || !collector}
	<div class="grid items-start gap-6 lg:grid-cols-12">
		<div class="rounded-[var(--radius-card)] border border-line bg-surface p-5 lg:col-span-7">
			<div class="grid gap-4 sm:grid-cols-2">
				<Skeleton class="h-10 w-full" rows={2} />
			</div>
			<Skeleton class="mt-4 h-10 w-full" />
			<Skeleton class="mt-4 h-10 w-1/2" />
		</div>
		<div class="rounded-[var(--radius-card)] border border-line bg-surface p-5 lg:col-span-5">
			<Skeleton class="h-5 w-2/3" />
			<Skeleton class="mt-3 h-3.5 w-full" rows={3} />
		</div>
	</div>
{:else if target.kind === 'business'}
	<div class="max-w-3xl min-w-0">
		{#if business}
			{#key business.id}
				<BusinessForm
					service={business}
					{services}
					onsaved={() => goto(`/targets/${id}`)}
					oncancel={() => goto(`/targets/${id}`)}
				/>
			{/key}
		{:else}
			<p class="text-sm text-ink-2">
				{m.deviceform_edit_business_missing()}
				<a href={withBase('/status?tab=services')} class="font-medium text-ink underline decoration-line-strong underline-offset-2 hover:text-signal-ink">{m.deviceform_edit_business_open()}</a>
			</p>
		{/if}
	</div>
{:else}
	<div class="grid items-start gap-6 lg:grid-cols-12">
		<div class="flex min-w-0 flex-col gap-6 lg:col-span-7">
			<Panel title={collector.label} description={m.deviceform_edit_type_fixed()}>
				{#snippet aside()}
					{#if target}
						<Plate tone="ghost" bare>
							<KindIcon kind={target.kind} class="size-3.5" />
							{target?.kind}
						</Plate>
					{/if}
				{/snippet}
				{#if target.managed}
					<!-- Managed by Docker labels: nothing to edit here until it is released. -->
					<ManagedNotice {target} canRelease={auth.can('monitors.manage')} onreleased={() => void load()} />
				{:else}
				<!-- Re-mounted per device so every field is seeded fresh. -->
				{#key target.id}
					<TargetForm
						{collector}
						{target}
						{targets}
						cancelHref={`/targets/${target.id}`}
						onsaved={(saved) => goto(`/targets/${saved.id}`)}
					/>
				{/key}
				{/if}
			</Panel>
			<!-- Relay, logs, services to watch and re-enrolment: settings, not data. -->
			{#if target.kind === 'agent'}
				{#key target.id}
					<AgentSettings {target} />
				{/key}
			{/if}
		</div>
		<aside class="min-w-0 lg:sticky lg:top-20 lg:col-span-5">
			<SetupNotice {collector} />
		</aside>
	</div>
{/if}
