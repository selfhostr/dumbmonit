<script lang="ts">
	/**
	 * The guided way to write a rule's condition: a few sentences instead of a
	 * query. Each row is "no data for 10 minutes", "changed", "crossed 3 times in
	 * 30 minutes" or "above 90 for 5 minutes"; several rows are joined by AND or
	 * OR, and a group of rows with its own AND or OR stands for parentheses
	 * ("disk full and (service down or no data)"). The server turns them into the
	 * ordinary rule (query, operator, threshold, hold), and "Check against live
	 * data" shows what that gives now.
	 *
	 * The draft is owned by the parent (`guided.ts`), which converts it on save.
	 */
	import { Plus, Trash2 } from 'lucide-svelte';
	import { m } from '#lib/paraglide/messages.js';
	import { previewGuidedCondition } from '#lib/api/index.js';
	import type { GuidedPreview } from '#lib/api/index.js';
	import { Button, Field } from '#lib/ui/index.js';
	import {
		COMPARISONS,
		MAX_ROWS,
		ROW_TYPES,
		WINDOW_UNITS,
		conditionFrom,
		isGroup,
		leafCount,
		newGroup,
		newRow,
		type GuidedDraft,
		type GuidedGroup,
		type GuidedRow,
		type RowType
	} from './guided';
	import { problemText } from './guidedText';
	import { HOLD_UNITS } from './units';
	import UnitInput from './UnitInput.svelte';

	interface Props {
		draft: GuidedDraft;
		/** Unique on the page: ids of the fields. */
		idPrefix: string;
	}

	let { draft = $bindable(), idPrefix }: Props = $props();

	const typeLabel = (type: RowType) =>
		({
			threshold: m.alerts_guided_type_threshold(),
			no_data: m.alerts_guided_type_no_data(),
			changed: m.alerts_guided_type_changed(),
			count: m.alerts_guided_type_count()
		})[type];

	/** Moving from one type to another keeps the metric and what still applies. */
	function setType(row: GuidedRow, type: RowType) {
		row.type = type;
		row.times = type === 'count' ? '3' : '1';
	}

	function remove(index: number) {
		draft.rows = draft.rows.filter((_, at) => at !== index);
	}

	function removeFromGroup(group: GuidedGroup, sub: number) {
		group.rows = group.rows.filter((_, at) => at !== sub);
	}

	/** Conditions in the rule, groups opened up: the server takes ten. */
	const leaves = $derived(leafCount(draft));

	let checking = $state(false);
	let preview = $state<GuidedPreview | null>(null);
	let previewError = $state<string | null>(null);

	async function check() {
		preview = null;
		previewError = null;
		const built = conditionFrom(draft);
		if ('problem' in built) {
			previewError = problemText(built.problem, built.row, built.sub);
			return;
		}
		checking = true;
		try {
			preview = await previewGuidedCondition(built.condition);
		} catch (cause) {
			previewError = cause instanceof Error ? cause.message : m.alerts_guided_preview_error();
		} finally {
			checking = false;
		}
	}
</script>

<div class="grid gap-3">
	{#if draft.rows.length > 1}
		<Field label={m.alerts_guided_join()} for={`${idPrefix}-join`} help={m.alerts_guided_match_help()}>
			<select id={`${idPrefix}-join`} class="input sm:max-w-xs" bind:value={draft.join}>
				<option value="all">{m.alerts_guided_join_all()}</option>
				<option value="any">{m.alerts_guided_join_any()}</option>
			</select>
		</Field>
	{/if}

	{#each draft.rows as entry, index (entry.key)}
		{#if isGroup(entry)}
			{@const gid = `${idPrefix}-g${entry.key}`}
			<fieldset class="grid gap-3 rounded-lg border border-line-strong bg-surface-2 p-3">
				<legend class="px-1 text-sm font-semibold text-ink">{m.alerts_guided_group({ number: index + 1 })}</legend>
				<Field label={m.alerts_guided_group_join()} for={`${gid}-join`}>
					<select id={`${gid}-join`} class="input sm:max-w-xs" bind:value={entry.join}>
						<option value="all">{m.alerts_guided_join_all()}</option>
						<option value="any">{m.alerts_guided_join_any()}</option>
					</select>
				</Field>
				{#each entry.rows as row, sub (row.key)}
					{@const number = `${index + 1}.${sub + 1}`}
					{@render rowFields(
						row,
						m.alerts_guided_row({ number }),
						m.alerts_guided_remove({ number }),
						entry.rows.length > 1 ? () => removeFromGroup(entry, sub) : null
					)}
				{/each}
				<div class="flex flex-wrap items-center gap-2">
					{#if leaves < MAX_ROWS}
						<Button type="button" variant="secondary" size="sm" onclick={() => (entry.rows = [...entry.rows, newRow()])}>
							<Plus class="size-4" aria-hidden="true" />
							{m.alerts_guided_group_add()}
						</Button>
					{/if}
					{#if draft.rows.length > 1}
						<Button type="button" variant="ghost" size="sm" onclick={() => remove(index)}>
							<Trash2 class="size-4" aria-hidden="true" />
							{m.alerts_guided_group_remove({ number: index + 1 })}
						</Button>
					{/if}
				</div>
			</fieldset>
		{:else}
			{@render rowFields(
				entry,
				m.alerts_guided_row({ number: index + 1 }),
				m.alerts_guided_remove({ number: index + 1 }),
				draft.rows.length > 1 ? () => remove(index) : null
			)}
		{/if}
	{/each}

	<div class="flex flex-wrap items-center gap-2">
		{#if leaves < MAX_ROWS}
			<Button type="button" variant="secondary" size="sm" onclick={() => (draft.rows = [...draft.rows, newRow()])}>
				<Plus class="size-4" aria-hidden="true" />
				{m.alerts_guided_add()}
			</Button>
		{/if}
		{#if leaves + 2 <= MAX_ROWS}
			<Button type="button" variant="secondary" size="sm" onclick={() => (draft.rows = [...draft.rows, newGroup(draft.join)])}>
				<Plus class="size-4" aria-hidden="true" />
				{m.alerts_guided_group_new()}
			</Button>
		{/if}
		<Button type="button" variant="ghost" size="sm" loading={checking} onclick={check}>{m.alerts_guided_preview()}</Button>
	</div>
	{#if draft.rows.some(isGroup)}
		<p class="text-[0.8125rem] text-ink-2">{m.alerts_guided_group_help()}</p>
	{/if}

	<div aria-live="polite">
		{#if previewError}
			<p class="text-[0.8125rem] font-medium text-warning-ink" role="alert">{previewError}</p>
		{:else if preview}
			<p class="tnum text-[0.8125rem] text-ink-2">
				{preview.total === 0
					? m.alerts_guided_preview_empty()
					: m.alerts_guided_preview_result({ firing: preview.firing, total: preview.total })}
			</p>
		{/if}
	</div>
</div>

<!-- One condition: its type, metric and what that type needs. -->
{#snippet rowFields(row: GuidedRow, legend: string, removeLabel: string, onremove: (() => void) | null)}
	{@const id = `${idPrefix}-${row.key}`}
	<fieldset class="grid gap-3 rounded-lg border border-line bg-surface p-3">
		<legend class="px-1 text-sm font-semibold text-ink">{legend}</legend>
		<div class="grid gap-3 sm:grid-cols-2">
			<Field label={m.alerts_guided_type()} for={`${id}-type`}>
				<select
					id={`${id}-type`}
					class="input"
					value={row.type}
					onchange={(e) => setType(row, (e.currentTarget as HTMLSelectElement).value as RowType)}
				>
					{#each ROW_TYPES as type (type)}
						<option value={type}>{typeLabel(type)}</option>
					{/each}
				</select>
			</Field>
			<Field label={m.alerts_guided_metric()} for={`${id}-metric`} help={m.alerts_guided_metric_help()}>
				<input
					id={`${id}-metric`}
					class="input font-mono text-[0.8125rem]"
					bind:value={row.metric}
					placeholder="dumbmonit_cpu_usage_percent"
					autocomplete="off"
					spellcheck="false"
				/>
			</Field>
		</div>

		{#if row.type === 'threshold' || row.type === 'count'}
			<div class="grid gap-3 sm:grid-cols-3">
				<Field label={m.alerts_guided_operator()} for={`${id}-op`}>
					<select id={`${id}-op`} class="input" bind:value={row.operator}>
						{#each COMPARISONS as op (op)}
							<option value={op}>{op}</option>
						{/each}
					</select>
				</Field>
				<Field label={m.alerts_guided_value()} for={`${id}-value`}>
					<input id={`${id}-value`} type="number" step="any" inputmode="decimal" class="input tnum" bind:value={row.value} />
				</Field>
				{#if row.type === 'threshold'}
					<Field label={m.alerts_guided_hold()} for={`${id}-hold`}>
						<UnitInput id={`${id}-hold`} bind:value={row.holdText} bind:unit={row.holdUnit} choices={HOLD_UNITS} label={m.alerts_guided_hold()} min={0} />
					</Field>
				{/if}
			</div>
		{/if}

		{#if row.type !== 'threshold'}
			<div class="grid gap-3 sm:grid-cols-3">
				<Field label={m.alerts_guided_window()} for={`${id}-window`}>
					<UnitInput id={`${id}-window`} bind:value={row.windowText} bind:unit={row.windowUnit} choices={WINDOW_UNITS} label={m.alerts_guided_window()} min={1} />
				</Field>
				{#if row.type === 'changed' || row.type === 'count'}
					<Field
						label={m.alerts_guided_times()}
						for={`${id}-times`}
						help={row.type === 'count' ? m.alerts_guided_count_help() : undefined}
					>
						<input id={`${id}-times`} type="number" step="1" min="1" inputmode="numeric" class="input tnum" bind:value={row.times} />
					</Field>
				{/if}
			</div>
		{/if}

		{#if onremove}
			<div>
				<Button type="button" variant="ghost" size="sm" onclick={onremove} aria-label={removeLabel}>
					<Trash2 class="size-4" aria-hidden="true" />
				</Button>
			</div>
		{/if}
	</fieldset>
{/snippet}
