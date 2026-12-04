<script lang="ts">
	/**
	 * Status › Services: one row per business service — its state (a plate,
	 * icon and word), what is wrong when it is not healthy, and how many of its
	 * components are. A row opens in place: the tree of its state down to the
	 * monitor that fails, its latest changes and, for administrators, edit and
	 * delete. The service is also a monitor: pick it in an SLO, an SLA report
	 * or a status page like any other. `?service=<id>` opens that row.
	 */
	import { Layers, Plus } from 'lucide-svelte';
	import { page } from '$app/state';
	import { m } from '#lib/paraglide/messages.js';
	import {
		deleteBusinessService,
		getBusinessService,
		listBusinessServices,
		type BusinessService,
		type BusinessServiceDetail,
		type BusinessState
	} from '#lib/api/index.js';
	import { auth } from '#lib/stores/auth.svelte.js';
	import { stateTone } from '#lib/business.js';
	import { formatDateTime, formatRelative } from '#lib/format.js';
	import { Button, Confirm, EmptyState, ErrorNotice, Panel, Plate, Skeleton } from '#lib/ui/index.js';
	import BusinessForm from './BusinessForm.svelte';
	import StateTree from './StateTree.svelte';

	const canWrite = $derived(auth.isAdmin);

	const STATE_WORDS: Record<BusinessState, () => string> = {
		ok: () => m.business_state_ok(),
		warning: () => m.business_state_warning(),
		down: () => m.business_state_down(),
		unknown: () => m.business_state_unknown(),
		paused: () => m.business_state_paused()
	};

	let services = $state<BusinessService[]>([]);
	let loading = $state(true);
	let loadError = $state<unknown>(null);

	async function load(signal?: AbortSignal) {
		loadError = null;
		try {
			services = await listBusinessServices(signal);
			const asked = Number(page.url.searchParams.get('service'));
			const linked = services.find((s) => s.id === asked);
			if (linked && open === null) void toggle(linked);
		} catch (cause) {
			if (cause instanceof DOMException && cause.name === 'AbortError') return;
			loadError = cause;
		} finally {
			loading = false;
		}
	}

	$effect(() => {
		const controller = new AbortController();
		void load(controller.signal);
		return () => controller.abort();
	});

	// --- Form ------------------------------------------------------------------

	/** `'new'`, the id being edited, or nothing. */
	let editing = $state<'new' | number | null>(null);

	function saved(next: BusinessServiceDetail) {
		const exists = services.some((s) => s.id === next.id);
		services = (exists ? services.map((s) => (s.id === next.id ? next : s)) : [...services, next]).sort((a, b) => a.name.localeCompare(b.name));
		editing = null;
		open = next.id;
		detail = next;
		// A service that now contains another one changes the state of the services above it.
		void load();
	}

	// --- Detail ----------------------------------------------------------------

	let open = $state<number | null>(null);
	let detail = $state<BusinessServiceDetail | null>(null);
	let detailError = $state<unknown>(null);
	let detailRun = 0;

	async function toggle(service: BusinessService) {
		if (open === service.id) {
			open = null;
			return;
		}
		open = service.id;
		detail = null;
		detailError = null;
		const run = ++detailRun;
		try {
			const loaded = await getBusinessService(service.id);
			if (run === detailRun) detail = loaded;
		} catch (cause) {
			if (run === detailRun) detailError = cause;
		}
	}

	let deleting = $state<number | null>(null);
	let deleteError = $state<unknown>(null);

	async function remove(service: BusinessService) {
		deleting = service.id;
		deleteError = null;
		try {
			await deleteBusinessService(service.id);
			services = services.filter((s) => s.id !== service.id);
			open = null;
		} catch (cause) {
			deleteError = cause;
		} finally {
			deleting = null;
		}
	}

	// --- Words -------------------------------------------------------------------

	function ruleWords(service: BusinessService): string {
		if (service.aggregation === 'all') return m.business_rule_all();
		if (service.aggregation === 'worst') return m.business_rule_worst();
		return m.business_rule_at_least({ min: service.min_ok, total: service.components.length });
	}

	/** One line under the name: the cause when something is wrong, else how many components hold. */
	function summary(service: BusinessService): string {
		if (service.cause && service.state !== 'ok') return service.cause;
		return m.business_healthy_of({ healthy: service.healthy, total: service.total });
	}
</script>

<div class="grid gap-4">
	<div class="flex flex-wrap items-start justify-between gap-3">
		<p class="max-w-2xl text-sm text-ink-2 max-sm:hidden">{m.business_tab_description()}</p>
		{#if canWrite && editing === null}
			<Button variant="secondary" onclick={() => (editing = 'new')}>
				<Plus class="size-4" aria-hidden="true" />
				{m.business_new()}
			</Button>
		{/if}
	</div>

	{#if editing === 'new'}
		<BusinessForm service={null} {services} onsaved={saved} oncancel={() => (editing = null)} />
	{/if}

	{#if loadError}
		<ErrorNotice error={loadError} title={m.business_load_error()} onretry={() => void load()} />
	{:else if loading}
		<div class="grid gap-2">
			<Skeleton class="h-16 w-full" />
			<Skeleton class="h-16 w-full" />
		</div>
	{:else if services.length === 0}
		{#if editing !== 'new'}
			<EmptyState
				icon={Layers}
				title={m.business_empty_title()}
				description={m.business_empty_description()}
				primary={canWrite ? { label: m.business_new(), onclick: () => (editing = 'new') } : undefined}
			/>
		{/if}
	{:else}
		<Panel padded={false}>
			<ul class="divide-y divide-line" role="list" aria-label={m.business_list_aria()}>
				{#each services as service (service.id)}
					<li>
						{#if editing === service.id}
							<div class="p-3">
								<BusinessForm {service} {services} onsaved={saved} oncancel={() => (editing = null)} />
							</div>
						{:else}
							<button
								type="button"
								class="grid min-h-16 w-full gap-x-6 gap-y-2 px-4 py-3 text-start hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-signal sm:grid-cols-[minmax(0,1.2fr)_minmax(0,2fr)_minmax(0,auto)] sm:items-center sm:px-5"
								aria-expanded={open === service.id}
								aria-controls={`business-${service.id}-detail`}
								onclick={() => toggle(service)}
							>
								<span class="min-w-0">
									<span class="block truncate font-semibold text-ink">{service.name}</span>
									<span class="mt-0.5 block text-[0.8125rem] text-ink-2">{ruleWords(service)}</span>
								</span>
								<span class="min-w-0 break-words text-[0.8125rem] text-ink-2">{summary(service)}</span>
								<span class="flex flex-wrap items-center gap-2 justify-self-start sm:justify-self-end">
									{#if !service.alert}<Plate tone="ghost" label={m.business_alert_off()} bare />{/if}
									<Plate tone={stateTone(service.state)} label={STATE_WORDS[service.state]()} />
								</span>
							</button>

							{#if open === service.id}
								<div id={`business-${service.id}-detail`} class="grid gap-4 border-t border-line bg-canvas-deep/40 px-4 py-4 sm:px-5">
									{#if detailError}
										<ErrorNotice error={detailError} title={m.business_load_error()} />
									{:else if !detail || detail.id !== service.id}
										<Skeleton class="h-32 w-full" />
									{:else}
										{#if detail.description}<p class="max-w-2xl text-sm text-ink">{detail.description}</p>{/if}
										{#if detail.state_since}
											<p class="text-[0.8125rem] text-ink-2">{m.business_since({ when: formatRelative(detail.state_since) })}</p>
										{/if}
										<div class="grid gap-5 lg:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
											<div class="min-w-0">
												<p class="mb-2 text-sm font-semibold text-ink">{m.business_tree_title()}</p>
												<StateTree root={detail.tree} />
											</div>
											<div class="min-w-0">
												<p class="mb-2 text-sm font-semibold text-ink">{m.business_history_title()}</p>
												{#if detail.history.length === 0}
													<p class="text-sm text-ink-2">{m.business_history_empty()}</p>
												{:else}
													<ul class="grid gap-2.5" role="list">
														{#each detail.history as change (change.at + change.state)}
															<li class="grid gap-0.5">
																<span class="flex flex-wrap items-center gap-2">
																	<Plate tone={stateTone(change.state)} label={STATE_WORDS[change.state]()} />
																	<span class="text-[0.8125rem] text-ink-2">{formatDateTime(change.at)}</span>
																</span>
																{#if change.cause}<span class="ps-1 text-[0.8125rem] text-ink-2 break-words">{change.cause}</span>{/if}
															</li>
														{/each}
													</ul>
												{/if}
											</div>
										</div>
										<p class="max-w-2xl text-[0.8125rem] text-ink-2">{m.business_use_hint()}</p>
										{#if canWrite}
											<div class="flex flex-wrap items-center gap-2">
												<Button variant="secondary" size="sm" onclick={() => (editing = service.id)}>{m.business_edit()}</Button>
												<Confirm confirmLabel={m.business_delete_confirm()} loading={deleting === service.id} onconfirm={() => remove(service)}>{m.business_delete()}</Confirm>
											</div>
											{#if deleteError}<ErrorNotice error={deleteError} title={m.business_delete_error()} />{/if}
										{/if}
									{/if}
								</div>
							{/if}
						{/if}
					</li>
				{/each}
			</ul>
		</Panel>
	{/if}
</div>
