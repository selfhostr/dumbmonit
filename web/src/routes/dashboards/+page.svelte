<script lang="ts">
	import { docTitle } from '#lib/stores/page-title.svelte.js';
	/**
	 * Dashboards: the account's own, then those other accounts share, and the
	 * home page. A new one starts empty, or from a template (the Overview
	 * itself, homelab, network, servers), and opens in edit mode; an imported
	 * file (exported from any DumbMonit) becomes a private copy, renamed if the
	 * name is taken. The home page is the Overview or one of these, for this
	 * account, and for every account when an administrator sets it.
	 */
	import { untrack } from 'svelte';
	import { page } from '$app/state';
	import { goto } from '#lib/navigation.js';
	import { withBase } from '#lib/paths.js';
	import { FileUp, House, LayoutDashboard, LayoutTemplate, Plus } from 'lucide-svelte';
	import { m } from '#lib/paraglide/messages.js';
	import { createDashboard, listDashboards, type Dashboard } from '#lib/api/dashboards.js';
	import { MAX_NAME, freeName, parseImport } from '#lib/dashboards/widgets.js';
	import { TEMPLATE_IDS, TEMPLATE_RANGE, templateWidgets, type TemplateId } from '#lib/dashboards/templates.js';
	import { auth } from '#lib/stores/auth.svelte.js';
	import { homeStore } from '#lib/stores/home.svelte.js';
	import { Button, EmptyState, ErrorNotice, Field, PageHeader, Panel, Plate, Skeleton } from '#lib/ui/index.js';

	let dashboards = $state<Dashboard[] | null>(null);
	let loadError = $state<unknown>(null);
	let saveError = $state<unknown>(null);
	let importProblem = $state<string | null>(null);
	let busy = $state(false);
	let creating = $state(false);
	let newName = $state('');
	/** What the new dashboard starts from: empty, or a template. */
	let start = $state<'blank' | TemplateId>('blank');
	/** The name was typed by hand: a template no longer renames it. */
	let named = $state(false);
	let fileInput = $state<HTMLInputElement | null>(null);

	const TEMPLATE_NAME: Record<TemplateId, () => string> = {
		overview: () => m.dashboards_template_overview(),
		homelab: () => m.dashboards_template_homelab(),
		network: () => m.dashboards_template_network(),
		servers: () => m.dashboards_template_servers()
	};
	const TEMPLATE_TEXT: Record<'blank' | TemplateId, () => string> = {
		blank: () => m.dashboards_template_blank_text(),
		overview: () => m.dashboards_template_overview_text(),
		homelab: () => m.dashboards_template_homelab_text(),
		network: () => m.dashboards_template_network_text(),
		servers: () => m.dashboards_template_servers_text()
	};
	const STARTS: ('blank' | TemplateId)[] = ['blank', ...TEMPLATE_IDS];

	$effect(() => {
		const controller = new AbortController();
		listDashboards(controller.signal)
			.then((rows) => {
				dashboards = rows;
				loadError = null;
			})
			.catch((cause) => {
				if (cause instanceof DOMException && cause.name === 'AbortError') return;
				loadError = cause;
			});
		return () => controller.abort();
	});

	const mine = $derived((dashboards ?? []).filter((d) => d.mine));
	const others = $derived((dashboards ?? []).filter((d) => !d.mine));

	function openCreate() {
		creating = !creating;
		saveError = null;
		importProblem = null;
	}

	function pick(next: 'blank' | TemplateId) {
		start = next;
		if (!named) newName = next === 'blank' ? '' : freeName(TEMPLATE_NAME[next](), mine.map((d) => d.name));
	}

	/** "Start from the Overview": the form, with the Overview already picked. */
	function fromOverview() {
		creating = true;
		saveError = null;
		importProblem = null;
		named = false;
		pick('overview');
	}

	// `?start=overview` (the command palette's "Start from the Overview")
	// opens the form that way, once per visit of that address.
	let asked = '';
	$effect(() => {
		const href = page.url.href;
		if (dashboards === null || href === asked) return;
		asked = href;
		if (page.url.searchParams.get('start') === 'overview') untrack(fromOverview);
	});

	// --- Home page -----------------------------------------------------------
	$effect(() => {
		const controller = new AbortController();
		void homeStore.load(controller.signal);
		return () => controller.abort();
	});
	const home = $derived(homeStore.ready ? homeStore.data : null);
	/** Only shared dashboards can open for every account. */
	const shareable = $derived((dashboards ?? []).filter((d) => d.shared));
	let homeBusy = $state(false);
	let homeError = $state<unknown>(null);
	let homeSaved = $state('');

	/** "inherit", "overview" or a dashboard id, as the select holds it. */
	const accountValue = $derived(home ? (home.choice === 'dashboard' ? String(home.choice_dashboard_id) : home.choice) : 'inherit');
	const instanceValue = $derived(home?.instance_dashboard_id != null ? String(home.instance_dashboard_id) : '');

	async function saveHome(run: () => Promise<void>) {
		homeBusy = true;
		homeError = null;
		homeSaved = '';
		try {
			await run();
			homeSaved = m.dashboards_home_saved();
		} catch (cause) {
			homeError = cause;
		} finally {
			homeBusy = false;
		}
	}

	function chooseHome(event: Event) {
		const value = (event.currentTarget as HTMLSelectElement).value;
		void saveHome(() =>
			value === 'inherit' || value === 'overview' ? homeStore.choose(value) : homeStore.choose('dashboard', Number(value))
		);
	}

	function chooseInstanceHome(event: Event) {
		const value = (event.currentTarget as HTMLSelectElement).value;
		void saveHome(() => homeStore.setInstance(value === '' ? null : Number(value)));
	}

	function templateWords() {
		return {
			cpu: m.dashboards_template_cpu(),
			memory: m.dashboards_template_memory(),
			disk: m.dashboards_template_disk(),
			traffic: m.dashboards_template_traffic(),
			interfaces: m.dashboards_template_interfaces(),
			errors: m.dashboards_template_errors(),
			latency: m.dashboards_template_latency()
		};
	}

	async function create(event: SubmitEvent) {
		event.preventDefault();
		if (!newName.trim()) return;
		busy = true;
		saveError = null;
		try {
			const made = await createDashboard(
				start === 'blank'
					? { name: newName.trim(), shared: false, range_secs: 3600, widgets: [] }
					: { name: newName.trim(), shared: false, range_secs: TEMPLATE_RANGE[start], widgets: templateWidgets(start, templateWords()) }
			);
			void goto(`/dashboards/${made.id}?edit=1`);
		} catch (cause) {
			saveError = cause;
		} finally {
			busy = false;
		}
	}

	async function importFile(event: Event) {
		const input = event.currentTarget as HTMLInputElement;
		const file = input.files?.[0];
		input.value = '';
		if (!file) return;
		importProblem = null;
		saveError = null;
		const payload = parseImport(await file.text());
		if (!payload) {
			importProblem = m.dashboards_import_invalid();
			return;
		}
		busy = true;
		try {
			const made = await createDashboard({ ...payload, name: freeName(payload.name, mine.map((d) => d.name)) });
			void goto(`/dashboards/${made.id}`);
		} catch (cause) {
			saveError = cause;
		} finally {
			busy = false;
		}
	}
</script>

<svelte:head><title>{docTitle(m.dashboards_title())}</title></svelte:head>

<PageHeader title={m.dashboards_title()} description={m.dashboards_description()}>
	{#snippet actions()}
		<Button onclick={() => fileInput?.click()} loading={busy && !creating}><FileUp class="size-4" aria-hidden="true" />{m.dashboards_import()}</Button>
		<Button onclick={fromOverview}><LayoutTemplate class="size-4" aria-hidden="true" />{m.dashboards_from_overview()}</Button>
		<Button variant="primary" onclick={openCreate} aria-expanded={creating}><Plus class="size-4" aria-hidden="true" />{m.dashboards_new()}</Button>
	{/snippet}
</PageHeader>

<input bind:this={fileInput} type="file" accept="application/json,.json" class="sr-only" tabindex="-1" aria-hidden="true" onchange={importFile} />

<div class="flex flex-col gap-4">
	{#if importProblem}<ErrorNotice error={null} title={importProblem} compact />{/if}
	{#if saveError && !creating}<ErrorNotice error={saveError} />{/if}

	{#if creating}
		<Panel title={m.dashboards_new()}>
			<form class="flex max-w-2xl flex-col gap-4" onsubmit={create}>
				<fieldset class="m-0 flex min-w-0 flex-col gap-2 border-0 p-0">
					<legend class="mb-2 p-0 text-sm font-medium text-ink">{m.dashboards_start_from()}</legend>
					<div class="grid gap-2 sm:grid-cols-2">
						{#each STARTS as option (option)}
							<label
								class={`flex min-h-12 cursor-pointer items-start gap-3 rounded-lg border px-3 py-2.5 has-[:focus-visible]:outline-2 has-[:focus-visible]:outline-offset-2 has-[:focus-visible]:outline-info ${start === option ? 'border-ink bg-surface-2' : 'border-line hover:bg-surface-2'}`}
							>
								<input type="radio" name="dashboards-start" value={option} checked={start === option} onchange={() => pick(option)} class="mt-1 size-4 shrink-0 accent-[var(--color-signal)]" />
								<span class="min-w-0">
									<span class="block text-sm font-semibold text-ink">{option === 'blank' ? m.dashboards_template_blank() : TEMPLATE_NAME[option]()}</span>
									<span class="block text-[0.8125rem] text-ink-2">{TEMPLATE_TEXT[option]()}</span>
								</span>
							</label>
						{/each}
					</div>
				</fieldset>
				<Field label={m.dashboards_name()} for="dashboards-new-name">
					<!-- svelte-ignore a11y_autofocus -->
					<input id="dashboards-new-name" class="input" maxlength={MAX_NAME} required bind:value={newName} oninput={() => (named = newName.trim() !== '')} autocomplete="off" autofocus />
				</Field>
				{#if saveError}<ErrorNotice error={saveError} />{/if}
				<div class="flex flex-wrap gap-2">
					<Button type="submit" variant="primary" loading={busy}>{m.dashboards_create()}</Button>
					<Button onclick={() => (creating = false)}>{m.dashboards_cancel()}</Button>
				</div>
			</form>
		</Panel>
	{/if}

	{#if loadError}
		<ErrorNotice error={loadError} />
	{:else if dashboards === null}
		<Skeleton rows={3} class="h-12 w-full" />
	{:else if dashboards.length === 0}
		{#if !creating}
			<EmptyState
				icon={LayoutDashboard}
				title={m.dashboards_empty_title()}
				description={m.dashboards_empty_description()}
				primary={{ label: m.dashboards_from_overview(), onclick: fromOverview }}
				secondary={{ label: m.dashboards_new(), onclick: openCreate }}
			/>
		{/if}
	{:else}
		{#snippet rows(list: Dashboard[])}
			<ul class="flex flex-col divide-y divide-line">
				{#each list as d (d.id)}
					<li>
						<a href={withBase(`/dashboards/${d.id}`)} class="flex min-h-12 items-center gap-3 rounded-lg px-2 py-2 hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-signal">
							<LayoutDashboard class="size-4 shrink-0 text-ink-3" aria-hidden="true" />
							<span class="min-w-0 flex-1 truncate text-sm font-medium text-ink" dir="auto">{d.name}</span>
							{#if d.mine && d.shared}
								<Plate tone="info" label={m.dashboards_state_shared()} />
							{:else if !d.mine}
								<span class="shrink-0 truncate text-xs text-ink-2" dir="auto">{m.dashboards_shared_by({ owner: d.owner })}</span>
							{/if}
						</a>
					</li>
				{/each}
			</ul>
		{/snippet}
		{#if mine.length > 0}
			<Panel title={m.dashboards_yours()} padded={false}>
				<div class="px-2 py-2">{@render rows(mine)}</div>
			</Panel>
		{/if}
		{#if others.length > 0}
			<Panel title={m.dashboards_shared_with_you()} padded={false}>
				<div class="px-2 py-2">{@render rows(others)}</div>
			</Panel>
		{/if}
		{#if home}
			<Panel title={m.dashboards_home_title()} description={m.dashboards_home_description()}>
				<div class="grid gap-4 sm:grid-cols-2">
					<Field label={m.dashboards_home_yours()} for="dashboards-home-account">
						<select id="dashboards-home-account" class="input" value={accountValue} onchange={chooseHome} disabled={homeBusy}>
							<option value="inherit">
								{home.instance_dashboard_name ? m.dashboards_home_inherit_named({ name: home.instance_dashboard_name }) : m.dashboards_home_inherit()}
							</option>
							<option value="overview">{m.misc_nav_overview()}</option>
							{#each dashboards ?? [] as d (d.id)}
								<option value={String(d.id)}>{d.mine ? d.name : m.dashboards_home_option_shared({ name: d.name, owner: d.owner })}</option>
							{/each}
						</select>
					</Field>
					{#if auth.isAdmin}
						<Field label={m.dashboards_home_instance()} for="dashboards-home-instance" help={m.dashboards_home_instance_help()}>
							<select id="dashboards-home-instance" class="input" value={instanceValue} onchange={chooseInstanceHome} disabled={homeBusy}>
								<option value="">{m.misc_nav_overview()}</option>
								{#each shareable as d (d.id)}
									<option value={String(d.id)}>{d.mine ? d.name : m.dashboards_home_option_shared({ name: d.name, owner: d.owner })}</option>
								{/each}
							</select>
						</Field>
					{/if}
				</div>
				{#if homeError}<div class="mt-3"><ErrorNotice error={homeError} compact /></div>{/if}
				<p class="sr-only" role="status" aria-live="polite">{homeSaved}</p>
				{#if homeStore.dashboard}
					<p class="mt-3 flex items-center gap-2 text-sm text-ink-2">
						<House class="size-4 shrink-0" aria-hidden="true" />
						<span class="min-w-0">{m.dashboards_home_now({ name: homeStore.dashboard.name })}</span>
					</p>
				{/if}
			</Panel>
		{/if}
	{/if}
</div>
