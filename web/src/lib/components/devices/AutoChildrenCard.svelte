<script lang="ts" module>
	/** Monitor types whose metrics describe nodes or guests. */
	export const AUTO_CHILDREN_KINDS = [
		'proxmox',
		'vsphere',
		'xcpng',
		'hyperv',
		'nutanix',
		'kubernetes',
		'agent',
		'synology',
		'truenas',
		'unraid'
	];

	/** Types that often have no guest: the card shows only when they have some. */
	const QUIET_KINDS = ['agent', 'synology', 'truenas', 'unraid'];
</script>

<script lang="ts">
	/**
	 * Automatic child monitors of a hypervisor or cluster: on/off, the rules,
	 * and the plan of a sync (what is created, linked, updated or removed)
	 * shown before anything is turned on. Each step says its action in words,
	 * never by colour alone. An agent or a NAS shows the card only when it
	 * runs virtual machines or containers, or the sync is already on.
	 */
	import { CircleCheck, CircleMinus } from 'lucide-svelte';
	import { m } from '#lib/paraglide/messages.js';
	import type {
		AutoChildAction,
		AutoChildReason,
		AutoChildStep,
		AutoChildrenReport,
		AutoChildrenRules,
		AutoChildrenSettings,
		Target
	} from '#lib/api/index.js';
	import { getAutoChildren, previewAutoChildren, saveAutoChildren, syncAutoChildren } from '#lib/api/auto_children.js';
	import { auth } from '#lib/stores/auth.svelte.js';
	import { formatDateTime, formatRelative } from '#lib/format.js';
	import { Button, Disclosure, DocLink, ErrorNotice, Field } from '#lib/ui/index.js';

	let { target }: { target: Target } = $props();

	let settings = $state<AutoChildrenSettings | null>(null);
	let report = $state<AutoChildrenReport | null>(null);
	let error = $state<unknown>(null);
	let busy = $state<'preview' | 'save' | 'sync' | 'off' | null>(null);
	let synced = $state(false);

	// The rules as typed: lists are comma-separated text until sent.
	let nodes = $state(true);
	let vms = $state(true);
	let containers = $state(true);
	let include = $state('');
	let exclude = $state('');
	let tags = $state('');
	let runningOnly = $state(false);
	let graceDays = $state(7);
	let folder = $state('');

	const canManage = $derived(auth.can('monitors.manage'));
	const uid = $props.id();

	function fill(rules: AutoChildrenRules) {
		nodes = rules.nodes;
		vms = rules.vms;
		containers = rules.containers;
		include = rules.include.join(', ');
		exclude = rules.exclude.join(', ');
		tags = rules.tags.join(', ');
		runningOnly = rules.running_only;
		graceDays = rules.grace_days;
		folder = rules.folder;
	}

	const list = (text: string) =>
		text
			.split(',')
			.map((item) => item.trim())
			.filter((item) => item.length > 0);

	const draft = $derived<AutoChildrenRules>({
		nodes,
		vms,
		containers,
		include: list(include),
		exclude: list(exclude),
		tags: list(tags),
		running_only: runningOnly,
		grace_days: Number(graceDays) || 0,
		folder: folder.trim()
	});
	const dirty = $derived(settings !== null && JSON.stringify(draft) !== JSON.stringify(settings.rules));

	$effect(() => {
		const id = target.id;
		const kind = target.kind;
		const controller = new AbortController();
		settings = null;
		report = null;
		getAutoChildren(id, controller.signal)
			.then((loaded) => {
				settings = loaded;
				fill(loaded.rules);
				// An agent or a NAS shows the card only when it has guests: one
				// silent preview tells.
				if (QUIET_KINDS.includes(kind) && !loaded.enabled && loaded.children === 0 && auth.can('monitors.manage')) {
					previewAutoChildren(id, undefined, controller.signal)
						.then((plan) => (report = plan))
						.catch(() => {});
				}
			})
			.catch((cause) => {
				if (!controller.signal.aborted) error = cause;
			});
		return () => controller.abort();
	});

	const hidden = $derived(
		settings === null ||
			!settings.supported ||
			(QUIET_KINDS.includes(target.kind) &&
				!settings.enabled &&
				settings.children === 0 &&
				!(report?.steps.length ?? 0))
	);

	async function preview() {
		busy = 'preview';
		error = null;
		synced = false;
		try {
			report = await previewAutoChildren(target.id, draft);
		} catch (cause) {
			error = cause;
		} finally {
			busy = null;
		}
	}

	/** Saves the rules (and on/off), then syncs when on. */
	async function save(enabled: boolean, andSync: boolean) {
		busy = andSync ? 'sync' : enabled ? 'save' : 'off';
		error = null;
		synced = false;
		try {
			settings = await saveAutoChildren(target.id, enabled, draft);
			fill(settings.rules);
			if (andSync) {
				report = await syncAutoChildren(target.id);
				settings = await getAutoChildren(target.id);
				synced = true;
			}
			return true;
		} catch (cause) {
			error = cause;
			return false;
		} finally {
			busy = null;
		}
	}

	const ORDER: AutoChildAction[] = ['create', 'link', 'update', 'missing', 'remove', 'release', 'skip', 'keep'];
	const GROUP: Record<AutoChildAction, () => string> = {
		create: () => m.devices_autochildren_group_create(),
		link: () => m.devices_autochildren_group_link(),
		update: () => m.devices_autochildren_group_update(),
		keep: () => m.devices_autochildren_group_keep(),
		missing: () => m.devices_autochildren_group_missing(),
		remove: () => m.devices_autochildren_group_remove(),
		release: () => m.devices_autochildren_group_release(),
		skip: () => m.devices_autochildren_group_skip()
	};
	const KIND = {
		node: () => m.devices_autochildren_kind_node(),
		vm: () => m.devices_autochildren_kind_vm(),
		container: () => m.devices_autochildren_kind_container()
	};
	const MATCH = {
		origin: () => '',
		mac: () => m.devices_autochildren_match_mac(),
		ip: () => m.devices_autochildren_match_ip(),
		agent: () => m.devices_autochildren_match_agent(),
		name: () => m.devices_autochildren_match_name()
	};

	function reasonText(reason: AutoChildReason | null, monitor: string): string {
		switch (reason) {
			case 'dismissed':
				return m.devices_autochildren_reason_dismissed();
			case 'stopped':
				return m.devices_autochildren_reason_stopped();
			case 'no_address':
				return m.devices_autochildren_reason_no_address();
			case 'ambiguous':
				return m.devices_autochildren_reason_ambiguous();
			case 'linked_elsewhere':
				return m.devices_autochildren_reason_linked_elsewhere({ monitor });
			case 'represented_by_parent':
				return m.devices_autochildren_reason_represented();
			case 'would_loop':
				return m.devices_autochildren_reason_would_loop({ monitor });
			case 'gone':
				return m.devices_autochildren_reason_gone();
			case 'excluded':
				return m.devices_autochildren_reason_excluded();
			default:
				return '';
		}
	}

	function detail(step: AutoChildStep): string {
		const monitor = step.target_name ?? '';
		const parent = step.parent_name ?? target.name;
		switch (step.action) {
			case 'create':
				return m.devices_autochildren_create_detail({ address: step.address ?? '', parent });
			case 'link':
				return m.devices_autochildren_link_detail({ monitor, match: MATCH[step.matched_by ?? 'origin'](), parent });
			case 'update':
				return [
					monitor,
					...step.changes.map((change) =>
						change === 'parent'
							? m.devices_autochildren_change_parent({ parent })
							: change === 'name'
								? m.devices_autochildren_change_name()
								: change === 'address'
									? m.devices_autochildren_change_address({ address: step.address ?? '' })
									: m.devices_autochildren_change_restore()
					)
				].join(' – ');
			case 'keep':
				return monitor;
			case 'missing': {
				const date = formatDateTime(step.remove_after);
				const when = step.adopted
					? m.devices_autochildren_missing_adopted({ date })
					: m.devices_autochildren_missing_created({ date });
				return step.reason === 'dismissed' ? when : `${reasonText(step.reason, monitor)} ${when}`;
			}
			case 'remove':
				return m.devices_autochildren_remove_detail();
			case 'release':
				return m.devices_autochildren_release_detail();
			default:
				return reasonText(step.reason, monitor);
		}
	}

	/** Steps by action; a removed-by-hand child that is gone is nobody's business. */
	const groups = $derived(
		ORDER.map((action) => ({
			action,
			steps: (report?.steps ?? []).filter(
				(s) => s.action === action && !(s.reason === 'dismissed' && (action === 'missing' || action === 'release'))
			)
		})).filter((group) => group.steps.length > 0)
	);
	const errors = $derived(report?.outcome?.errors ?? []);
</script>

{#snippet rows(steps: AutoChildStep[])}
	<ul class="divide-y divide-line">
		{#each steps as step (step.key)}
			<li class="grid gap-x-3 gap-y-0.5 py-2 sm:grid-cols-[minmax(0,1fr)_minmax(0,2fr)] sm:items-baseline">
				<p class="flex min-w-0 flex-wrap items-baseline gap-x-2">
					<span class="break-words text-sm font-semibold text-ink">{step.name}</span>
					<span class="text-xs text-ink-2">{KIND[step.kind]()}{step.node ? ` / ${step.node}` : ''}</span>
				</p>
				<p class="break-words text-[0.8125rem] text-ink-2">{detail(step)}</p>
			</li>
		{/each}
	</ul>
{/snippet}

{#if error && !settings}
	<section class="faceplate mt-6 px-5 py-4 max-sm:px-4">
		<ErrorNotice {error} title={m.devices_autochildren_heading()} />
	</section>
{:else if settings && !hidden}
	<section class="faceplate mt-6 px-5 py-4 max-sm:px-4" aria-labelledby={`${uid}-title`}>
		<div class="flex flex-wrap items-center gap-x-3 gap-y-1">
			<h2 id={`${uid}-title`} class="text-base font-semibold tracking-tight text-ink">{m.devices_autochildren_heading()}</h2>
			{#if settings.enabled}
				<span class="inline-flex items-center gap-1.5 text-sm font-semibold text-signal">
					<CircleCheck class="size-4" aria-hidden="true" />
					{m.devices_autochildren_state_on()}
				</span>
			{:else}
				<span class="inline-flex items-center gap-1.5 text-sm font-medium text-ink-2">
					<CircleMinus class="size-4" aria-hidden="true" />
					{m.devices_autochildren_state_off()}
				</span>
			{/if}
		</div>
		<p class="mt-1 max-w-[70ch] text-[0.8125rem] text-ink-2">{m.devices_autochildren_intro()}</p>

		{#if settings.enabled || settings.children > 0}
			<p class="mt-2 flex flex-wrap gap-x-4 gap-y-1 text-[0.8125rem] text-ink-2">
				<span>{m.devices_autochildren_linked_count({ count: settings.children })}</span>
				{#if settings.last_sync_at}
					<span>{m.devices_autochildren_last_sync({ when: formatRelative(settings.last_sync_at) })}</span>
				{/if}
			</p>
		{/if}
		{#if settings.last_error}
			<p class="mt-2 whitespace-pre-line break-words text-[0.8125rem] text-warning">{settings.last_error}</p>
		{/if}

		{#if canManage}
			<Disclosure title={m.devices_autochildren_rules()} class="mt-4" open={!settings.enabled}>
				<div class="grid gap-4">
					<fieldset class="grid gap-1">
						<legend class="mb-1 text-sm font-medium text-ink">{m.devices_autochildren_create_for()}</legend>
						<div class="flex flex-wrap gap-x-5">
							<label class="inline-flex min-h-10 items-center gap-2 text-sm text-ink">
								<input type="checkbox" class="size-4 shrink-0 accent-[var(--color-signal)]" bind:checked={nodes} />
								{m.devices_autochildren_nodes()}
							</label>
							<label class="inline-flex min-h-10 items-center gap-2 text-sm text-ink">
								<input type="checkbox" class="size-4 shrink-0 accent-[var(--color-signal)]" bind:checked={vms} />
								{m.devices_autochildren_vms()}
							</label>
							<label class="inline-flex min-h-10 items-center gap-2 text-sm text-ink">
								<input type="checkbox" class="size-4 shrink-0 accent-[var(--color-signal)]" bind:checked={containers} />
								{m.devices_autochildren_containers()}
							</label>
						</div>
					</fieldset>
					<div class="grid gap-4 sm:grid-cols-2">
						<Field label={m.devices_autochildren_include()} for={`${uid}-include`} help={m.devices_autochildren_include_help()}>
							<input id={`${uid}-include`} class="input h-10" bind:value={include} placeholder="web*, db-*" />
						</Field>
						<Field label={m.devices_autochildren_exclude()} for={`${uid}-exclude`} help={m.devices_autochildren_exclude_help()}>
							<input id={`${uid}-exclude`} class="input h-10" bind:value={exclude} placeholder="test-*" />
						</Field>
						<Field label={m.devices_autochildren_tags()} for={`${uid}-tags`} help={m.devices_autochildren_tags_help()}>
							<input id={`${uid}-tags`} class="input h-10" bind:value={tags} placeholder="prod" />
						</Field>
						<Field label={m.devices_autochildren_folder()} for={`${uid}-folder`} help={m.devices_autochildren_folder_help()}>
							<input id={`${uid}-folder`} class="input h-10" bind:value={folder} maxlength="200" />
						</Field>
						<Field label={m.devices_autochildren_grace()} for={`${uid}-grace`} help={m.devices_autochildren_grace_help()}>
							<input id={`${uid}-grace`} class="input h-10 max-w-32" type="number" min="1" max="365" bind:value={graceDays} />
						</Field>
						<label class="inline-flex min-h-10 items-center gap-2 self-start text-sm text-ink sm:mt-7">
							<input type="checkbox" class="size-4 shrink-0 accent-[var(--color-signal)]" bind:checked={runningOnly} />
							{m.devices_autochildren_running_only()}
						</label>
					</div>
				</div>
			</Disclosure>

			<div class="mt-4 flex flex-wrap items-center gap-2">
				<Button variant="secondary" onclick={preview} loading={busy === 'preview'} disabled={busy !== null}>
					{m.devices_autochildren_preview()}
				</Button>
				{#if settings.enabled}
					<Button variant="primary" onclick={() => save(true, true)} loading={busy === 'sync'} disabled={busy !== null}>
						{m.devices_autochildren_sync()}
					</Button>
					{#if dirty}
						<Button variant="secondary" onclick={() => save(true, false)} loading={busy === 'save'} disabled={busy !== null}>
							{m.devices_autochildren_save()}
						</Button>
					{/if}
					<Button variant="ghost" onclick={() => save(false, false)} loading={busy === 'off'} disabled={busy !== null}>
						{m.devices_autochildren_disable()}
					</Button>
				{:else}
					<Button variant="primary" onclick={() => save(true, true)} loading={busy === 'sync'} disabled={busy !== null || !report}>
						{m.devices_autochildren_enable()}
					</Button>
				{/if}
				<DocLink page="using/auto-children/" class="ms-auto" />
			</div>
			<p class="mt-1 text-[0.8125rem] text-ink-2">
				{settings.enabled ? m.devices_autochildren_on_note() : m.devices_autochildren_off_note()}
			</p>
		{/if}

		{#if error}
			<ErrorNotice {error} class="mt-3" />
		{/if}

		{#if report}
			<div class="mt-4 border-t border-line pt-3" role="status">
				<h3 class="text-sm font-semibold text-ink">{synced ? m.devices_autochildren_done() : m.devices_autochildren_plan_heading()}</h3>
				{#if !report.metrics_available}
					<p class="mt-2 text-[0.8125rem] text-warning">{m.devices_autochildren_no_metrics()}</p>
				{:else}
					{#if !report.observed}
						<p class="mt-2 text-[0.8125rem] text-ink-2">{m.devices_autochildren_not_observed()}</p>
					{:else if groups.length === 0}
						<p class="mt-2 text-[0.8125rem] text-ink-2">{m.devices_autochildren_plan_empty()}</p>
					{/if}
					{#if errors.length > 0}
						<div class="mt-2 text-[0.8125rem] text-warning">
							<p class="font-semibold">{m.devices_autochildren_errors()}</p>
							<ul class="mt-1 list-disc ps-5">
								{#each errors as line, index (index)}<li class="break-words">{line}</li>{/each}
							</ul>
						</div>
					{/if}
					{#each groups as group (group.action)}
						{#if group.action === 'keep' || group.action === 'skip'}
							<Disclosure title={GROUP[group.action]()} summary={String(group.steps.length)} class="mt-3">
								{@render rows(group.steps)}
							</Disclosure>
						{:else}
							<section class="mt-3">
								<h4 class="flex items-baseline gap-2 text-sm font-semibold text-ink">
									{GROUP[group.action]()}
									<span class="font-normal tabular-nums text-ink-2">{group.steps.length}</span>
								</h4>
								{@render rows(group.steps)}
							</section>
						{/if}
					{/each}
				{/if}
			</div>
		{/if}
	</section>
{/if}
