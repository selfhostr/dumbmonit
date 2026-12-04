<script lang="ts">
	/**
	 * One side of a correlation (the cause, or the symptoms): a short list of
	 * conditions on the rule, the device kind or a tag, each either required or
	 * excluded — the same conditions as a channel's routing filter, read the
	 * same way (OR within a field, AND across fields, exclusions win).
	 *
	 * The rule field suggests the rules this instance has; any uid is accepted.
	 */
	import { untrack } from 'svelte';
	import { Plus, X } from 'lucide-svelte';
	import type { AlertRule, ChannelMatcher, MatchCondition } from '#lib/api/index.js';
	import { m } from '#lib/paraglide/messages.js';

	interface Props {
		value: ChannelMatcher;
		/** Prefix for element ids, unique on the page. */
		idPrefix: string;
		/** Read by screen readers before each row ("Cause", "Symptoms"). */
		label: string;
		rules: AlertRule[];
		onchange: (next: ChannelMatcher) => void;
		disabled?: boolean;
	}

	let { value, idPrefix, label, rules, onchange, disabled = false }: Props = $props();

	type Row = { mode: 'include' | 'exclude'; field: 'tag' | 'kind' | 'rule'; key: string; value: string };

	function toRows(matcher: ChannelMatcher): Row[] {
		const rows: Row[] = [];
		for (const [mode, list] of [
			['include', matcher.include],
			['exclude', matcher.exclude]
		] as const) {
			for (const condition of list) {
				rows.push({
					mode,
					field: condition.field,
					key: condition.field === 'tag' ? condition.key : '',
					value: condition.value
				});
			}
		}
		return rows;
	}

	// Seeded once when the form opens: the draft must not follow list refreshes.
	const initial = untrack(() => toRows(value));
	let rows = $state<Row[]>(initial.length > 0 ? initial : [{ mode: 'include', field: 'rule', key: '', value: '' }]);

	function emit() {
		const include: MatchCondition[] = [];
		const exclude: MatchCondition[] = [];
		for (const row of rows) {
			const text = row.value.trim();
			if (!text) continue;
			if (row.field === 'tag' && !row.key.trim()) continue;
			const condition: MatchCondition =
				row.field === 'tag' ? { field: 'tag', key: row.key.trim(), value: text } : { field: row.field, value: text };
			(row.mode === 'include' ? include : exclude).push(condition);
		}
		onchange({ include, exclude });
	}

	function addRow() {
		rows = [...rows, { mode: 'include', field: 'rule', key: '', value: '' }];
	}

	function removeRow(index: number) {
		rows = rows.filter((_, i) => i !== index);
		emit();
	}

	const listId = $derived(`${idPrefix}-rules`);
</script>

<datalist id={listId}>
	{#each rules as rule (rule.uid)}
		<option value={rule.uid}>{rule.name}</option>
	{/each}
</datalist>

<div class="grid gap-2">
	{#each rows as row, index (index)}
		<div class="flex flex-wrap items-center gap-2">
			<select
				class="input w-[7.5rem] max-sm:h-10"
				bind:value={row.mode}
				{disabled}
				onchange={emit}
				aria-label={`${label}: ${m.notifications_matcher_mode()}`}
			>
				<option value="include">{m.notifications_matcher_only()}</option>
				<option value="exclude">{m.notifications_matcher_except()}</option>
			</select>
			<select
				class="input w-[8.5rem] max-sm:h-10"
				bind:value={row.field}
				{disabled}
				onchange={emit}
				aria-label={`${label}: ${m.notifications_matcher_field()}`}
			>
				<option value="rule">{m.notifications_matcher_field_rule()}</option>
				<option value="kind">{m.notifications_matcher_field_kind()}</option>
				<option value="tag">{m.notifications_matcher_field_tag()}</option>
			</select>
			{#if row.field === 'tag'}
				<input
					class="input w-[8rem] max-sm:h-10"
					bind:value={row.key}
					{disabled}
					placeholder="site"
					autocomplete="off"
					aria-label={`${label}: ${m.notifications_matcher_tag_name()}`}
					oninput={emit}
				/>
				<span class="text-ink-3" aria-hidden="true">=</span>
			{/if}
			<input
				class="input min-w-[9rem] flex-1 max-sm:h-10"
				bind:value={row.value}
				{disabled}
				list={row.field === 'rule' ? listId : undefined}
				placeholder={row.field === 'tag' ? 'cellar' : row.field === 'kind' ? 'proxmox' : 'host_down'}
				autocomplete="off"
				aria-label={`${label}: ${m.notifications_matcher_value()}`}
				oninput={emit}
			/>
			<button
				type="button"
				class="inline-flex size-10 items-center justify-center rounded-lg border border-line-strong text-ink-2 transition hover:text-ink disabled:opacity-50"
				disabled={disabled || rows.length === 1}
				aria-label={`${label}: ${m.notifications_matcher_remove()}`}
				onclick={() => removeRow(index)}
			>
				<X class="size-4" aria-hidden="true" />
			</button>
		</div>
	{/each}

	<button
		type="button"
		class="inline-flex min-h-10 w-fit items-center gap-1.5 text-sm font-semibold text-ink"
		{disabled}
		onclick={addRow}
	>
		<Plus class="size-4" aria-hidden="true" />
		{m.notifications_matcher_add()}
	</button>
</div>
