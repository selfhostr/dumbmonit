<script lang="ts">
	/**
	 * Adds or edits one correlation rule: a name, the cause, the symptoms,
	 * what they must share (device, site or a tag), the window, in minutes, and
	 * how long a symptom that fires first waits for its cause, in seconds.
	 * The sentence under the fields says the rule back before it is saved.
	 */
	import { untrack } from 'svelte';
	import {
		CORRELATION_HOLD_MAX_SECS,
		CORRELATION_WINDOW_MAX_SECS,
		CORRELATION_WINDOW_MIN_SECS,
		type AlertRule,
		type ChannelMatcher,
		type CorrelationPayload,
		type CorrelationRule,
		type CorrelationScope
	} from '#lib/api/index.js';
	import { Button, ErrorNotice, Field, Toggle } from '#lib/ui/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import ConditionRows from './ConditionRows.svelte';
	import { scopeSentence } from './summary';

	interface Props {
		/** Present when editing, absent when adding. */
		rule?: CorrelationRule;
		rules: AlertRule[];
		onsave: (payload: CorrelationPayload) => Promise<void>;
		oncancel: () => void;
	}

	let { rule, rules, onsave, oncancel }: Props = $props();

	const start = untrack(() => rule);
	const idPrefix = `correlation-${start?.id ?? 'new'}`;

	let name = $state(start?.name ?? '');
	let enabled = $state(start?.enabled ?? true);
	let cause = $state<ChannelMatcher>(start?.cause ?? { include: [], exclude: [] });
	let symptom = $state<ChannelMatcher>(start?.symptom ?? { include: [], exclude: [] });
	let scopeKind = $state<'device' | 'site' | 'tag'>(start?.scope.kind ?? 'device');
	const startScope = start?.scope;
	let tagKey = $state(startScope?.kind === 'tag' ? startScope.key : '');
	let minutes = $state(Math.round((start?.window_secs ?? 300) / 60));
	/** Seconds a symptom without its cause waits before notifying; 0: none. */
	let holdSecs = $state(start?.hold_secs ?? 0);
	let saving = $state(false);
	let error = $state<unknown>(null);

	const minMinutes = CORRELATION_WINDOW_MIN_SECS / 60;
	const maxMinutes = CORRELATION_WINDOW_MAX_SECS / 60;

	const scope = $derived<CorrelationScope>(
		scopeKind === 'tag'
			? { kind: 'tag', key: tagKey.trim() }
			: scopeKind === 'site'
				? { kind: 'site' }
				: { kind: 'device' }
	);
	const windowOk = $derived(Number.isInteger(minutes) && minutes >= minMinutes && minutes <= maxMinutes);
	const holdOk = $derived(Number.isInteger(holdSecs) && holdSecs >= 0 && holdSecs <= CORRELATION_HOLD_MAX_SECS);
	const ready = $derived(
		name.trim() !== '' &&
			cause.include.length > 0 &&
			symptom.include.length > 0 &&
			(scopeKind !== 'tag' || tagKey.trim() !== '') &&
			windowOk &&
			holdOk
	);
	const sentence = $derived(scopeSentence(scope, windowOk ? minutes * 60 : 0));

	async function save(event: SubmitEvent) {
		event.preventDefault();
		if (!ready || saving) return;
		saving = true;
		error = null;
		try {
			await onsave({ name: name.trim(), enabled, cause, symptom, scope, window_secs: minutes * 60, hold_secs: holdSecs });
		} catch (failure) {
			error = failure;
		} finally {
			saving = false;
		}
	}
</script>

<form class="grid gap-4 rounded-lg border border-line bg-surface-2 p-3 sm:p-4" onsubmit={save}>
	<div class="flex flex-wrap items-end gap-4">
		<Field label={m.alerts_correlation_name()} for={`${idPrefix}-name`} class="min-w-[min(100%,16rem)] flex-1">
			<input
				id={`${idPrefix}-name`}
				class="input w-full max-sm:h-10"
				bind:value={name}
				maxlength="100"
				autocomplete="off"
				placeholder={m.alerts_correlation_name_placeholder()}
				disabled={saving}
			/>
		</Field>
		<Field label={m.alerts_correlation_enabled()} for={`${idPrefix}-enabled`} inline>
			<Toggle id={`${idPrefix}-enabled`} bind:checked={enabled} disabled={saving} label={m.alerts_correlation_enabled()} />
		</Field>
	</div>

	<fieldset class="grid gap-2">
		<legend class="text-[0.8125rem] font-semibold text-ink">{m.alerts_correlation_cause()}</legend>
		<p class="text-[0.8125rem] text-ink-2">{m.alerts_correlation_cause_help()}</p>
		<ConditionRows
			value={cause}
			idPrefix={`${idPrefix}-cause`}
			label={m.alerts_correlation_cause()}
			{rules}
			disabled={saving}
			onchange={(next) => (cause = next)}
		/>
	</fieldset>

	<fieldset class="grid gap-2">
		<legend class="text-[0.8125rem] font-semibold text-ink">{m.alerts_correlation_symptom()}</legend>
		<p class="text-[0.8125rem] text-ink-2">{m.alerts_correlation_symptom_help()}</p>
		<ConditionRows
			value={symptom}
			idPrefix={`${idPrefix}-symptom`}
			label={m.alerts_correlation_symptom()}
			{rules}
			disabled={saving}
			onchange={(next) => (symptom = next)}
		/>
	</fieldset>

	<div class="flex flex-wrap items-end gap-4">
		<Field label={m.alerts_correlation_scope()} for={`${idPrefix}-scope`} help={scopeKind === 'site' ? m.alerts_correlation_scope_site_help() : undefined}>
			<select id={`${idPrefix}-scope`} class="input w-[10rem] max-sm:h-10" bind:value={scopeKind} disabled={saving}>
				<option value="device">{m.alerts_correlation_scope_device()}</option>
				<option value="site">{m.alerts_correlation_scope_site()}</option>
				<option value="tag">{m.alerts_correlation_scope_tag()}</option>
			</select>
		</Field>
		{#if scopeKind === 'tag'}
			<Field label={m.alerts_correlation_scope_tag_key()} for={`${idPrefix}-tag`}>
				<input
					id={`${idPrefix}-tag`}
					class="input w-[9rem] max-sm:h-10"
					bind:value={tagKey}
					placeholder="rack"
					autocomplete="off"
					disabled={saving}
				/>
			</Field>
		{/if}
		<Field
			label={m.alerts_correlation_window()}
			for={`${idPrefix}-window`}
			error={windowOk ? null : m.alerts_correlation_window_range({ min: minMinutes, max: maxMinutes })}
		>
			<input
				id={`${idPrefix}-window`}
				class="input tnum w-[7rem] max-sm:h-10"
				type="number"
				inputmode="numeric"
				min={minMinutes}
				max={maxMinutes}
				step="1"
				bind:value={minutes}
				disabled={saving}
			/>
		</Field>
		<Field
			label={m.alerts_correlation_hold()}
			for={`${idPrefix}-hold`}
			help={m.alerts_correlation_hold_help()}
			error={holdOk ? null : m.alerts_correlation_hold_range({ max: CORRELATION_HOLD_MAX_SECS })}
		>
			<input
				id={`${idPrefix}-hold`}
				class="input tnum w-[7rem] max-sm:h-10"
				type="number"
				inputmode="numeric"
				min="0"
				max={CORRELATION_HOLD_MAX_SECS}
				step="1"
				bind:value={holdSecs}
				disabled={saving}
			/>
		</Field>
	</div>

	<p class="text-[0.8125rem] text-ink-2">{sentence}</p>

	{#if error}
		<ErrorNotice {error} title={m.alerts_correlation_error_save()} />
	{/if}

	<div class="flex flex-wrap justify-end gap-2">
		<Button variant="ghost" onclick={oncancel} disabled={saving}>{m.alerts_form_cancel()}</Button>
		<Button variant="primary" type="submit" loading={saving} disabled={!ready}>{m.alerts_correlation_save()}</Button>
	</div>
</form>
