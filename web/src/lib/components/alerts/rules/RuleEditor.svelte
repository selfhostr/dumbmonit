<script lang="ts">
	import { withBase } from '#lib/paths.js';
	/**
	 * Inline editor for one rule: the knobs an operator actually turns —
	 * threshold, hold, severity, who gets told, how often — never the query
	 * builder. A shipped rule keeps its name and words; a rule you wrote is
	 * yours to rename.
	 *
	 * Save sends the rule back whole (`payloadFrom`) with the edited fields
	 * overridden, so the server never zeroes a field the editor does not show.
	 */
	import { untrack } from 'svelte';
	import type { AlertRule, AlertRulePayload, Channel, RuleOperator } from '#lib/api/index.js';
	import { ApiError, updateAlertRule } from '#lib/api/index.js';
	import { Button, Field, Segmented } from '#lib/ui/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import {
		escalateOptions as escalateChoices,
		windowOptions as windowChoices,
		repeatOptions as repeatChoices,
		severityOptions,
		anomalySummary,
		clearLabel,
		fromSeverityWord,
		payloadFrom,
		toSeverityWord,
		withCurrent,
		type SeverityWord
	} from './options';
	import { HOLD_UNITS, durationText, thresholdShape, toStored, type DurationUnit } from './units';
	import { GROUP_KEYS, badRegex, joinRegex, splitRegex, type LogGroupBy } from './logRegex';
	import UnitInput from './UnitInput.svelte';
	import OverridesEditor from './OverridesEditor.svelte';
	import BacktestPanel from './BacktestPanel.svelte';
	import GuidedConditionEditor from './GuidedConditionEditor.svelte';
	import { conditionFrom, draftFrom, newDraft, type GuidedDraft } from './guided';
	import { problemText } from './guidedText';
	import UnsavedBadge from '#lib/components/settings/UnsavedBadge.svelte';
	import { useDirtyTracker } from '#lib/settings/unsaved.svelte.js';

	interface Props {
		rule: AlertRule;
		channels: Channel[];
		/** Null while the channel list is loading or failed: the picker hides. */
		channelsError?: string | null;
		onsaved: (rule: AlertRule) => void;
		oncancel: () => void;
		/** Opened from "Test on history" (noise report): run the test straight away. */
		autoBacktest?: boolean;
	}

	let { rule, channels, channelsError = null, onsaved, oncancel, autoBacktest = false }: Props = $props();

	const OPERATORS: { id: RuleOperator; label: string }[] = $derived([
		{ id: '>', label: m.alerts_rules_edit_op_gt() },
		{ id: '>=', label: m.alerts_rules_edit_op_gte() },
		{ id: '<', label: m.alerts_rules_edit_op_lt() },
		{ id: '<=', label: m.alerts_rules_edit_op_lte() }
	]);

	const anomaly = $derived(rule.kind === 'anomaly');
	const logPattern = $derived(rule.kind === 'log_pattern');
	const forecast = $derived(rule.kind === 'forecast');
	const drift = $derived(rule.kind === 'drift');
	const prefix = $derived(`rule-${rule.id}`);

	// Drafts snapshot the rule as the server held it when the editor opened;
	// a background refresh must not overwrite what the operator is typing.
	const initial = untrack(() => rule);
	// The unit decides how the threshold is typed (units.ts): a duration in
	// minutes, hours or days, nothing at all for an on/off signal, else a number.
	const shape = thresholdShape(initial.unit);
	const flag = shape.kind === 'flag';
	const durationBase = shape.kind === 'duration' ? shape.base : 1;
	const durationChoices = shape.kind === 'duration' ? shape.choices : HOLD_UNITS;
	const startThreshold = durationText(initial.threshold, durationBase, durationChoices);
	const startClear = durationText(initial.clear_threshold, durationBase, durationChoices, startThreshold.unit);
	// No hold reads "0 minutes", not "0 days".
	const startHold = initial.for_secs === 0 ? { text: '0', unit: 'm' as DurationUnit } : durationText(initial.for_secs, 1, HOLD_UNITS);
	// A rule you wrote that compares a value can be written in plain sentences. One built
	// through the API with nested conditions stays in expert mode: the guided rows are flat.
	const startDraft = !initial.builtin && initial.kind === 'threshold' ? draftFrom(initial.condition) : null;
	const guidedEligible = !initial.builtin && initial.kind === 'threshold' && (!initial.condition || startDraft !== null);
	// 'guided' or 'expert' (a plain string: the segmented control binds one).
	let mode = $state(startDraft ? 'guided' : 'expert');
	let draft = $state<GuidedDraft>(startDraft ?? newDraft());
	const guidedMode = $derived(guidedEligible && mode === 'guided');
	let name = $state(initial.name);
	let description = $state(initial.description);
	// A log-pattern rule shows its message regex apart from the rest of the filter.
	const startLog = initial.kind === 'log_pattern' ? splitRegex(initial.query) : { filter: initial.query, regex: '' };
	let query = $state(startLog.filter);
	let logRegex = $state(startLog.regex);
	// Text (or the number a bound number field hands back), so an emptied field stays distinct from 0.
	let threshold = $state<string | number | null>(shape.kind === 'duration' ? startThreshold.text : String(initial.threshold));
	let thresholdUnit = $state<DurationUnit>(startThreshold.unit);
	// Empty: no hysteresis.
	let clearThreshold = $state<string | number | null>(
		initial.clear_threshold === null ? '' : shape.kind === 'duration' ? startClear.text : String(initial.clear_threshold)
	);
	let clearUnit = $state<DurationUnit>(startClear.unit);
	let operator = $state<RuleOperator>(initial.operator);
	let holdText = $state<string | number | null>(startHold.text);
	let holdUnit = $state<DurationUnit>(startHold.unit);
	let severity = $state<SeverityWord>(toSeverityWord(initial.severity));
	let selected = $state<number[]>([...initial.channels]);
	let repeatSecs = $state(initial.repeat_secs ?? 0);
	let escalateSecs = $state(initial.escalate_after_secs ?? 0);
	let logWindow = $state(initial.params.log_window_secs ?? 300);
	let logPerTarget = $state(initial.params.log_per_target ?? true);
	let logGroupBy = $state<LogGroupBy>(initial.params.log_group_by ?? 'none');
	// Forecast tiers (days before full) and drift noise guards, as text so an
	// emptied field stays distinct from 0.
	let warningDays = $state(String(initial.params.forecast_warning_days ?? 14));
	let criticalDays = $state(String(initial.params.forecast_critical_days ?? 7));
	let driftK = $state(String(initial.params.k));
	let driftMinValue = $state(String(initial.params.drift_min_value ?? 0));

	let saving = $state(false);
	let error = $state<string | null>(null);
	let hint = $state<string | null>(null);

	// Warns before leaving the page with unsaved edits (navigation, reload, tab close).
	const tracker = useDirtyTracker(() => ({
		name,
		description,
		query,
		mode,
		draft: JSON.stringify(draft),
		threshold,
		thresholdUnit,
		clearThreshold,
		clearUnit,
		operator,
		holdText,
		holdUnit,
		severity,
		selected: [...selected].sort((a, b) => a - b),
		repeatSecs,
		escalateSecs,
		logWindow,
		logPerTarget,
		logRegex,
		logGroupBy,
		warningDays,
		criticalDays,
		driftK,
		driftMinValue
	}));
	tracker.markClean();

	const repeatOptions = $derived(withCurrent(repeatChoices(), rule.repeat_secs ?? 0));
	const escalateOptions = $derived(withCurrent(escalateChoices(), rule.escalate_after_secs ?? 0));
	function groupLabel(key: LogGroupBy): string {
		switch (key) {
			case 'host':
				return m.logalert_group_host();
			case 'origin':
				return m.logalert_group_origin();
			case 'trap_oid':
				return m.logalert_group_trap();
			case 'message':
				return m.logalert_group_message();
			default:
				return m.logalert_group_none();
		}
	}

	const windowOptions = $derived(withCurrent(windowChoices(), rule.params.log_window_secs ?? 300));

	const enabledChannels = $derived(channels.filter((c) => c.enabled));
	/** What "all" means today, in plain words. */
	const allChannelsLabel = $derived(
		enabledChannels.length === 0
			? m.alerts_rules_edit_all_none()
			: enabledChannels.length === 1
				? m.alerts_rules_edit_all_one({ name: enabledChannels[0].name })
				: m.alerts_rules_edit_all_many({ count: enabledChannels.length })
	);

	/** "No channel yet — nothing is sent. [Add one under Notifications]." cut around its link. */
	const noChannelParts = $derived(
		m.alerts_rules_edit_no_channel({ link: '\u0000' + m.alerts_rules_edit_no_channel_link() + '\u0000' }).split('\u0000')
	);

	function toggleChannel(id: number, on: boolean) {
		selected = on ? [...selected, id] : selected.filter((c) => c !== id);
	}

	/**
	 * The rule as the form now stands, ready for the API; null (and the reason
	 * in `error`) when a field is not valid. Shared by Save and by the
	 * history test, which replays these unsaved values.
	 */
	function buildPayload(): AlertRulePayload | null {
		error = null;
		hint = null;
		const trimmedName = name.trim();
		if (!trimmedName) {
			error = m.alerts_rules_error_name();
			return null;
		}
		// The sentences become the rule on the server: what sits next to them is ignored.
		if (guidedMode) {
			const built = conditionFrom(draft);
			if ('problem' in built) {
				error = problemText(built.problem, built.row);
				return null;
			}
			return {
				...payloadFrom(rule),
				name: trimmedName,
				description: description.trim(),
				condition: built.condition,
				clear_threshold: null,
				for_secs: null,
				severity: fromSeverityWord(severity),
				channels: selected,
				repeat_secs: repeatSecs > 0 ? repeatSecs : null,
				escalate_after_secs: escalateSecs > 0 ? escalateSecs : null
			};
		}
		const trimmedQuery = query.trim();
		if (logPattern && badRegex(logRegex)) {
			error = m.logalert_regex_invalid();
			return null;
		}
		const trimmedQuery = logPattern ? joinRegex(query, logRegex) : query.trim();
		if (!trimmedQuery) {
			error = m.alerts_rules_edit_error_query();
			return null;
		}
		const forValue = toStored(holdText, holdUnit, 1, true);
		if (forValue === null || forValue < 0) {
			error = m.w8rules_editor_error_hold();
			return null;
		}
		// An on/off rule keeps its comparison as shipped: there is nothing to set.
		const thresholdValue =
			anomaly || flag
				? rule.threshold
				: shape.kind === 'duration'
					? (toStored(threshold, thresholdUnit, durationBase) ?? Number.NaN)
					: String(threshold ?? '').trim() === ''
						? Number.NaN
						: Number(threshold);
		if (!Number.isFinite(thresholdValue)) {
			error = m.alerts_rules_error_threshold();
			return null;
		}
		let clearValue: number | null = flag ? rule.clear_threshold : null;
		const clearFilled = clearThreshold !== null && String(clearThreshold).trim() !== '';
		if (!anomaly && !flag && clearFilled) {
			clearValue =
				shape.kind === 'duration'
					? (toStored(clearThreshold, clearUnit, durationBase) ?? Number.NaN)
					: Number(clearThreshold);
			if (!Number.isFinite(clearValue)) {
				error = m.alerts_rules_edit_error_clear_number();
				return null;
			}
			const firesAbove = operator === '>' || operator === '>=';
			if (firesAbove ? clearValue >= thresholdValue : clearValue <= thresholdValue) {
				error = firesAbove
					? m.alerts_rules_edit_error_clear_below()
					: m.alerts_rules_edit_error_clear_above();
				return null;
			}
		}
		let params = rule.params;
		if (logPattern) {
			params = { ...rule.params, log_window_secs: logWindow, log_per_target: logPerTarget, log_group_by: logGroupBy };
		} else if (forecast) {
			const warning = Number(warningDays);
			const critical = Number(criticalDays);
			if (!Number.isFinite(warning) || !Number.isFinite(critical) || critical <= 0 || warning < critical) {
				error = m.alerts_rules_forecast_error_tiers();
				return null;
			}
			params = { ...rule.params, forecast_warning_days: warning, forecast_critical_days: critical };
		} else if (drift) {
			const k = Number(driftK);
			const minValue = Number(driftMinValue);
			if (!Number.isFinite(k) || k <= 0) {
				error = m.alerts_rules_drift_error_k();
				return null;
			}
			if (!Number.isFinite(minValue) || minValue < 0) {
				error = m.alerts_rules_drift_error_min_value();
				return null;
			}
			params = { ...rule.params, k, drift_min_value: minValue };
		}
		return {
			...payloadFrom(rule),
			name: rule.builtin ? rule.name : trimmedName,
			description: rule.builtin ? rule.description : description.trim(),
			query: rule.builtin ? rule.query : trimmedQuery,
			condition: null,
			operator,
			threshold: thresholdValue,
			clear_threshold: clearValue,
			for_secs: forValue,
			severity: fromSeverityWord(severity),
			channels: selected,
			params,
			repeat_secs: repeatSecs > 0 ? repeatSecs : null,
			escalate_after_secs: escalateSecs > 0 ? escalateSecs : null
		};
	}

	async function submit(event: SubmitEvent) {
		event.preventDefault();
		const payload = buildPayload();
		if (!payload) return;
		saving = true;
		try {
			const saved = await updateAlertRule(rule.id, payload);
			tracker.markClean();
			onsaved(saved);
		} catch (cause) {
			error = cause instanceof Error ? cause.message : m.alerts_rules_edit_error_save();
			if (cause instanceof ApiError && cause.hint) hint = cause.hint;
		} finally {
			saving = false;
		}
	}

	function onkeydown(event: KeyboardEvent) {
		if (event.key === 'Escape' && !saving) {
			event.stopPropagation();
			oncancel();
		}
	}
</script>

<!-- Escape leaves the editor, from anywhere in it. -->
<svelte:window {onkeydown} />

<form class="mt-3 grid gap-4 border-t border-line pt-4" onsubmit={submit} aria-label={m.alerts_rules_edit_aria({ name: rule.name })}>
	{#if !rule.builtin}
		<div class="grid gap-4 sm:grid-cols-2">
			<Field label={m.alerts_form_name()} for={`${prefix}-name`} required>
				<input id={`${prefix}-name`} class="input" bind:value={name} />
			</Field>
			<Field label={m.alerts_rules_edit_description()} for={`${prefix}-description`}>
				<input id={`${prefix}-description`} class="input" bind:value={description} />
			</Field>
		</div>
		{#if guidedEligible}
			<Segmented
				legend={m.alerts_guided_mode_legend()}
				name={`${prefix}-mode`}
				options={[
					{ value: 'guided', label: m.alerts_guided_mode_guided() },
					{ value: 'expert', label: m.alerts_guided_mode_expert() }
				]}
				bind:value={mode}
			/>
		{/if}
		{#if guidedMode}
			<GuidedConditionEditor bind:draft idPrefix={`${prefix}-guided`} />
		{:else}
			<Field label={m.alerts_rules_query()} for={`${prefix}-query`} required help={m.alerts_rules_edit_query_help()}>
				<input
					id={`${prefix}-query`}
					class="input font-mono text-[0.8125rem]"
					bind:value={query}
					autocomplete="off"
					spellcheck="false"
				/>
			</Field>
			{#if guidedEligible && initial.condition}
				<p class="text-[0.8125rem] text-ink-2">{m.alerts_guided_expert_note()}</p>
			{/if}
		{/if}
	{/if}

	{#if anomaly}
		<Field label={m.alerts_rules_edit_detection()} for={`${prefix}-params`} help={m.alerts_rules_edit_detection_help()}>
			<p id={`${prefix}-params`} class="tnum text-[0.8125rem] text-ink-2">{anomalySummary(rule)}</p>
		</Field>
	{:else if flag}
		<div class="grid gap-4 sm:grid-cols-3">
			<div class="grid content-start gap-1 sm:col-span-2">
				<p class="text-sm font-semibold text-ink">{m.w8rules_editor_flag_label()}</p>
				{#if rule.description}
					<p class="text-[0.8125rem] text-ink">{rule.description}</p>
				{/if}
				<p class="text-[0.8125rem] text-ink-2">{m.w8rules_editor_flag_nothing()}</p>
			</div>
			<Field label={m.w8rules_editor_hold_label()} for={`${prefix}-for`} help={m.w8rules_editor_hold_help()}>
				<UnitInput id={`${prefix}-for`} bind:value={holdText} bind:unit={holdUnit} choices={HOLD_UNITS} label={m.w8rules_editor_hold_label()} min={0} />
			</Field>
		</div>
	{:else if !guidedMode}
		<div class="grid gap-4 sm:grid-cols-3">
			<Field label={m.alerts_rules_operator()} for={`${prefix}-op`}>
				<select id={`${prefix}-op`} class="input" bind:value={operator}>
					{#each OPERATORS as op (op.id)}
						<option value={op.id}>{op.label}</option>
					{/each}
				</select>
			</Field>
			{#if shape.kind === 'duration'}
				<Field label={m.alerts_rules_threshold()} for={`${prefix}-threshold`} required help={m.w8rules_editor_threshold_duration_help()}>
					<UnitInput id={`${prefix}-threshold`} bind:value={threshold} bind:unit={thresholdUnit} choices={durationChoices} label={m.alerts_rules_threshold()} />
				</Field>
			{:else}
				<Field label={m.alerts_rules_threshold()} for={`${prefix}-threshold`} required>
					<div class="relative">
						<input
							id={`${prefix}-threshold`}
							type="number"
							step="any"
							class={`input tnum ${rule.unit ? 'pe-12' : ''}`}
							bind:value={threshold}
						/>
						{#if rule.unit}
							<span class="label-tape pointer-events-none absolute top-1/2 inset-e-3 -translate-y-1/2" aria-hidden="true">{rule.unit}</span>
						{/if}
					</div>
				</Field>
			{/if}
			<Field label={m.w8rules_editor_hold_label()} for={`${prefix}-for`} help={m.w8rules_editor_hold_help()}>
				<UnitInput id={`${prefix}-for`} bind:value={holdText} bind:unit={holdUnit} choices={HOLD_UNITS} label={m.w8rules_editor_hold_label()} min={0} />
			</Field>
		</div>
		<div class="grid gap-4 sm:grid-cols-3">
			<Field
				label={clearLabel(operator)}
				for={`${prefix}-clear`}
				help={m.alerts_rules_edit_clear_help()}
			>
				{#if shape.kind === 'duration'}
					<UnitInput
						id={`${prefix}-clear`}
						bind:value={clearThreshold}
						bind:unit={clearUnit}
						choices={durationChoices}
						label={clearLabel(operator)}
						placeholder={m.alerts_over_none_placeholder()}
					/>
				{:else}
					<div class="relative">
						<input
							id={`${prefix}-clear`}
							type="number"
							step="any"
							class={`input tnum ${rule.unit ? 'pe-12' : ''}`}
							bind:value={clearThreshold}
							placeholder={m.alerts_over_none_placeholder()}
						/>
						{#if rule.unit}
							<span class="label-tape pointer-events-none absolute top-1/2 inset-e-3 -translate-y-1/2" aria-hidden="true">{rule.unit}</span>
						{/if}
					</div>
				{/if}
			</Field>
		</div>
	{/if}

	{#if forecast}
		<div class="grid gap-4 sm:grid-cols-3">
			<Field label={m.alerts_rules_forecast_warning()} for={`${prefix}-warning`} help={m.alerts_rules_forecast_tiers_help()}>
				<input id={`${prefix}-warning`} type="number" step="any" min="0" class="input tnum" bind:value={warningDays} />
			</Field>
			<Field label={m.alerts_rules_forecast_critical()} for={`${prefix}-critical`}>
				<input id={`${prefix}-critical`} type="number" step="any" min="0" class="input tnum" bind:value={criticalDays} />
			</Field>
		</div>
	{:else if drift}
		<div class="grid gap-4 sm:grid-cols-3">
			<Field label={m.alerts_rules_drift_k()} for={`${prefix}-k`} help={m.alerts_rules_drift_k_help()}>
				<input id={`${prefix}-k`} type="number" step="any" min="0" class="input tnum" bind:value={driftK} />
			</Field>
			<Field label={m.alerts_rules_drift_min_value()} for={`${prefix}-min-value`} help={m.alerts_rules_drift_min_value_help()}>
				<input id={`${prefix}-min-value`} type="number" step="any" min="0" class="input tnum" bind:value={driftMinValue} />
			</Field>
		</div>
	{/if}

	{#if logPattern}
		<div class="grid gap-4 sm:grid-cols-3">
			<Field label={m.logalert_window()} for={`${prefix}-window`}>
				<select id={`${prefix}-window`} class="input" bind:value={logWindow}>
					{#each windowOptions as option (option.value)}
						<option value={option.value}>{option.label}</option>
					{/each}
				</select>
			</Field>
			<div class="self-end sm:col-span-2">
				<label class="inline-flex min-h-10 items-center gap-2 text-sm text-ink">
					<input type="checkbox" class="size-4 accent-[var(--c-signal)]" bind:checked={logPerTarget} />
					{m.logalert_per_target()}
				</label>
				<p class="text-[0.8125rem] text-ink-2">{m.logalert_per_target_help()}</p>
			</div>
		</div>
		<div class="grid gap-4 sm:grid-cols-3">
			<Field label={m.logalert_regex()} for={`${prefix}-regex`} help={m.logalert_regex_help()} class="sm:col-span-2">
				<input
					id={`${prefix}-regex`}
					class="input font-mono text-[0.8125rem]"
					bind:value={logRegex}
					autocomplete="off"
					spellcheck="false"
					disabled={rule.builtin}
				/>
			</Field>
			<Field label={m.logalert_group_by()} for={`${prefix}-group-by`} help={m.logalert_group_by_help()}>
				<select id={`${prefix}-group-by`} class="input" bind:value={logGroupBy}>
					{#each GROUP_KEYS as key (key)}
						<option value={key}>{groupLabel(key)}</option>
					{/each}
				</select>
			</Field>
		</div>
	{/if}

	<div class="grid gap-4 sm:grid-cols-3">
		<Field label={m.alerts_history_severity()} for={`${prefix}-severity`}>
			<select id={`${prefix}-severity`} class="input" bind:value={severity}>
				{#each severityOptions() as option (option.id)}
					<option value={option.id}>{option.label}</option>
				{/each}
			</select>
		</Field>
		<Field label={m.alerts_rules_edit_repeat()} for={`${prefix}-repeat`} help={m.alerts_rules_edit_repeat_help()}>
			<select id={`${prefix}-repeat`} class="input" bind:value={repeatSecs}>
				{#each repeatOptions as option (option.value)}
					<option value={option.value}>{option.label}</option>
				{/each}
			</select>
		</Field>
		<Field label={m.alerts_rules_edit_escalate()} for={`${prefix}-escalate`} help={m.alerts_rules_edit_escalate_help()}>
			<select id={`${prefix}-escalate`} class="input" bind:value={escalateSecs}>
				{#each escalateOptions as option (option.value)}
					<option value={option.value}>{option.label}</option>
				{/each}
			</select>
		</Field>
		{#if anomaly}
			<Field label={m.w8rules_editor_hold_label()} for={`${prefix}-for`} help={m.w8rules_editor_hold_anomaly_help()}>
				<UnitInput id={`${prefix}-for`} bind:value={holdText} bind:unit={holdUnit} choices={HOLD_UNITS} label={m.w8rules_editor_hold_label()} min={0} />
			</Field>
		{/if}
	</div>

	<fieldset class="grid gap-1.5">
		<legend class="text-sm font-semibold text-ink">{m.alerts_rules_edit_notify_via()}</legend>
		{#if channelsError}
			<p class="text-[0.8125rem] text-ink-2">
				{m.alerts_rules_edit_channels_error({
					error: channelsError,
					state:
						rule.channels.length === 0
							? m.alerts_rules_edit_channels_state_all()
							: m.alerts_rules_edit_channels_state_n({ count: rule.channels.length })
				})}
			</p>
		{:else if channels.length === 0}
			<p class="text-[0.8125rem] text-ink-2">
				{noChannelParts[0]}<a href={withBase('/settings/notifications#notifications-channels')} class="text-ink hover:underline">{noChannelParts[1]}</a>{noChannelParts[2]}
			</p>
		{:else}
			<div class="flex flex-wrap gap-x-4 gap-y-1.5">
				{#each channels as channel (channel.id)}
					<label class="inline-flex min-h-10 items-center gap-2 text-sm text-ink sm:min-h-0">
						<input
							type="checkbox"
							class="size-4 accent-[var(--c-signal)]"
							checked={selected.includes(channel.id)}
							onchange={(e) => toggleChannel(channel.id, (e.currentTarget as HTMLInputElement).checked)}
						/>
						{channel.name}
						{#if !channel.enabled}
							<span class="label-tape">{m.alerts_rules_edit_channel_disabled()}</span>
						{/if}
					</label>
				{/each}
			</div>
			<p class="text-[0.8125rem] text-ink-2" aria-live="polite">
				{#if selected.length === 0}
					{m.alerts_rules_edit_none_ticked({ label: allChannelsLabel })}
				{:else}
					{m.alerts_rules_edit_only_ticked()}
				{/if}
			</p>
		{/if}
	</fieldset>

	{#if !anomaly}
		<OverridesEditor {rule} />
	{/if}

	<BacktestPanel {rule} getPayload={buildPayload} autoRun={autoBacktest} />

	{#if error}
		<p class="text-[0.8125rem] font-medium text-warning-ink" role="alert">
			{error}
			{#if hint}<span class="font-normal text-ink-2">{' '}{hint}</span>{/if}
		</p>
	{/if}

	<div class="flex flex-wrap items-center gap-2">
		<Button type="submit" variant="primary" size="sm" loading={saving}>{m.alerts_rules_edit_save()}</Button>
		<UnsavedBadge dirty={tracker.dirty} />
		<Button type="button" variant="ghost" size="sm" disabled={saving} onclick={oncancel}>{m.alerts_form_cancel()}</Button>
	</div>
</form>
