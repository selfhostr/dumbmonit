<script lang="ts">
	/**
	 * Correlation rules, under the alert rules: "when this cause and these
	 * symptoms start within a few minutes of each other on the same device,
	 * site or tag, it is one incident". The cause notifies; the symptoms are
	 * shown as suppressed, with their cause, and say nothing.
	 *
	 * Readable by every account of the instance, edited by admins and by the
	 * `monitors.manage` permission. Loads its own list; the engine picks a
	 * change up at its next evaluation.
	 */
	import { onMount } from 'svelte';
	import { Plus } from 'lucide-svelte';
	import {
		createCorrelation,
		deleteCorrelation,
		listCorrelations,
		updateCorrelation,
		type AlertRule,
		type CorrelationPayload,
		type CorrelationRule,
		type MatchCondition
	} from '#lib/api/index.js';
	import { Button, Confirm, DocLink, EmptyState, ErrorNotice, Panel, Plate, Skeleton, Toggle } from '#lib/ui/index.js';
	import { auth } from '#lib/stores/auth.svelte.js';
	import { m } from '#lib/paraglide/messages.js';
	import { rulesByUid } from '../helpers';
	import CorrelationForm from './CorrelationForm.svelte';
	import { conditionText, scopeSentence } from './summary';

	interface Props {
		/** The alert rules: suggested in the rule field, named in the list. */
		rules: AlertRule[];
	}

	let { rules }: Props = $props();

	const canEdit = $derived(auth.can('monitors.manage'));
	const rulesMap = $derived(rulesByUid(rules));

	let items = $state<CorrelationRule[]>([]);
	let loading = $state(true);
	let loadError = $state<unknown>(null);
	let actionError = $state<unknown>(null);
	/** `'new'`, the id of the rule being edited, or nothing. */
	let editing = $state<'new' | number | null>(null);
	let busyId = $state<number | null>(null);

	async function load() {
		loadError = null;
		try {
			items = await listCorrelations();
		} catch (cause) {
			loadError = cause;
		} finally {
			loading = false;
		}
	}

	onMount(() => {
		void load();
	});

	async function create(payload: CorrelationPayload) {
		await createCorrelation(payload);
		editing = null;
		await load();
	}

	async function update(id: number, payload: CorrelationPayload) {
		await updateCorrelation(id, payload);
		editing = null;
		await load();
	}

	function payloadOf(rule: CorrelationRule): CorrelationPayload {
		return {
			name: rule.name,
			enabled: rule.enabled,
			cause: rule.cause,
			symptom: rule.symptom,
			scope: rule.scope,
			window_secs: rule.window_secs,
			hold_secs: rule.hold_secs
		};
	}

	async function setEnabled(rule: CorrelationRule, enabled: boolean) {
		busyId = rule.id;
		actionError = null;
		try {
			await updateCorrelation(rule.id, { ...payloadOf(rule), enabled });
			await load();
		} catch (cause) {
			actionError = cause;
			await load();
		} finally {
			busyId = null;
		}
	}

	async function remove(rule: CorrelationRule) {
		busyId = rule.id;
		actionError = null;
		try {
			await deleteCorrelation(rule.id);
			await load();
		} catch (cause) {
			actionError = cause;
		} finally {
			busyId = null;
		}
	}

	const chips = (conditions: MatchCondition[]) => conditions.map((condition) => conditionText(condition, rulesMap));
</script>

{#snippet side(label: string, include: MatchCondition[], exclude: MatchCondition[])}
	<div class="flex min-w-0 flex-wrap items-baseline gap-x-2 gap-y-1 text-[0.8125rem]">
		<span class="w-20 shrink-0 text-ink-3">{label}</span>
		{#each chips(include) as text, i (i)}
			<span class="rounded-md border border-line bg-surface-2 px-1.5 py-0.5 text-ink break-all">{text}</span>
		{/each}
		{#if exclude.length > 0}
			<span class="text-ink-3">{m.notifications_matcher_except()}</span>
			{#each chips(exclude) as text, i (i)}
				<span class="rounded-md border border-dashed border-line-strong px-1.5 py-0.5 text-ink-2 break-all">{text}</span>
			{/each}
		{/if}
	</div>
{/snippet}

<Panel id="alert-correlations" title={m.alerts_correlation_title()} description={m.alerts_correlation_description()} class="mt-6">
	{#snippet aside()}
		<DocLink page="alerting/correlation/" />
		{#if canEdit && editing !== 'new'}
			<Button size="sm" variant="secondary" onclick={() => (editing = 'new')}>
				<Plus class="size-4" aria-hidden="true" />
				{m.alerts_correlation_add()}
			</Button>
		{/if}
	{/snippet}

	{#if editing === 'new'}
		<div class="mb-4">
			<CorrelationForm {rules} onsave={create} oncancel={() => (editing = null)} />
		</div>
	{/if}

	{#if actionError}
		<ErrorNotice error={actionError} title={m.alerts_correlation_error_save()} class="mb-3" />
	{/if}

	{#if loading}
		<Skeleton class="h-14 w-full" />
	{:else if loadError}
		<ErrorNotice error={loadError} title={m.alerts_correlation_error_load()} onretry={() => void load()} />
	{:else if items.length === 0 && editing !== 'new'}
		<EmptyState compact title={m.alerts_correlation_empty()} />
	{:else}
		<ul class="divide-y divide-line">
			{#each items as rule (rule.id)}
				<li class="py-3 first:pt-0 last:pb-0">
					{#if editing === rule.id}
						<CorrelationForm
							{rule}
							{rules}
							onsave={(payload) => update(rule.id, payload)}
							oncancel={() => (editing = null)}
						/>
					{:else}
						<div class="flex flex-wrap items-start gap-x-4 gap-y-2">
							<div class="grid min-w-0 flex-1 gap-1.5">
								<div class="flex flex-wrap items-center gap-2">
									<span class={`font-semibold ${rule.enabled ? 'text-ink' : 'text-ink-2'}`} dir="auto">{rule.name}</span>
									{#if !rule.enabled}
										<Plate tone="ghost" label={m.alerts_correlation_off()} bare />
									{/if}
								</div>
								<p class="text-[0.8125rem] text-ink-2">{scopeSentence(rule.scope, rule.window_secs)}</p>
								{#if rule.hold_secs > 0}
									<p class="text-[0.8125rem] text-ink-2">{m.alerts_correlation_summary_hold({ seconds: rule.hold_secs })}</p>
								{/if}
								{@render side(m.alerts_correlation_cause(), rule.cause.include, rule.cause.exclude)}
								{@render side(m.alerts_correlation_symptom(), rule.symptom.include, rule.symptom.exclude)}
							</div>
							{#if canEdit}
								<div class="flex shrink-0 flex-wrap items-center gap-2">
									<Toggle
										checked={rule.enabled}
										disabled={busyId === rule.id}
										label={m.alerts_correlation_enabled_named({ name: rule.name })}
										onchange={(next) => void setEnabled(rule, next)}
									/>
									<Button size="sm" variant="ghost" disabled={busyId === rule.id} onclick={() => (editing = rule.id)}>
										{m.alerts_correlation_edit()}
									</Button>
									<Confirm
										confirmLabel={m.alerts_correlation_delete_confirm()}
										loading={busyId === rule.id}
										onconfirm={() => remove(rule)}
									>
										{m.alerts_correlation_delete()}
									</Confirm>
								</div>
							{/if}
						</div>
					{/if}
				</li>
			{/each}
		</ul>
	{/if}
</Panel>
