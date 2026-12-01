<script lang="ts">
	/**
	 * Calculated metrics: a metric defined from existing ones (a ratio, a sum, a
	 * change or a sliding average) and then used in rules and queries by its
	 * name, `dumbmonit_calc_<name>`. Nothing is collected: the server turns the
	 * definition into MetricsQL where the name appears. Everyone reads; the
	 * `monitors.manage` permission adds, changes and deletes.
	 */
	import { onMount } from 'svelte';
	import type { CalculatedMetric, Calculation, CalculatedPreview } from '#lib/api/index.js';
	import {
		createCalculatedMetric,
		deleteCalculatedMetric,
		listCalculatedMetrics,
		previewCalculatedMetric,
		updateCalculatedMetric
	} from '#lib/api/index.js';
	import { auth } from '#lib/stores/auth.svelte.js';
	import { m } from '#lib/paraglide/messages.js';
	import { Button, Confirm, Disclosure, Field } from '#lib/ui/index.js';
	import { WINDOW_UNITS } from './guided';
	import { splitDuration, toStored, type DurationUnit } from './units';
	import UnitInput from './UnitInput.svelte';

	type Kind = Calculation['kind'];
	const KINDS: Kind[] = ['ratio', 'sum', 'delta', 'average'];
	const FUNCTIONS = ['avg', 'min', 'max', 'sum'] as const;
	const NAME = /^[a-z][a-z0-9_]{0,47}$/;

	let items = $state<CalculatedMetric[]>([]);
	let loadError = $state<string | null>(null);
	let open = $state(false);

	// The form: `editing` is null (closed), 0 (new) or the id being changed.
	let editing = $state<number | null>(null);
	let name = $state('');
	let kind = $state<string>('ratio');
	let numerator = $state('');
	let denominator = $state('');
	let percent = $state(true);
	let inputs = $state('');
	let metric = $state('');
	let windowText = $state<string | number | null>('1');
	let windowUnit = $state<DurationUnit>('h');
	let counter = $state(false);
	let fn = $state<string>('avg');
	let saving = $state(false);
	let formError = $state<string | null>(null);
	let checking = $state(false);
	let preview = $state<CalculatedPreview | null>(null);

	const canEdit = $derived(auth.can('monitors.manage'));

	async function load() {
		try {
			items = await listCalculatedMetrics();
			loadError = null;
		} catch (cause) {
			loadError = cause instanceof Error ? cause.message : m.alerts_calc_load_error();
		}
	}
	onMount(load);

	const kindLabel = (k: string) =>
		({
			ratio: m.alerts_calc_kind_ratio(),
			sum: m.alerts_calc_kind_sum(),
			delta: m.alerts_calc_kind_delta(),
			average: m.alerts_calc_kind_average()
		})[k] ?? k;
	const fnLabel = (f: string) =>
		({ avg: m.alerts_calc_fn_avg(), min: m.alerts_calc_fn_min(), max: m.alerts_calc_fn_max(), sum: m.alerts_calc_fn_sum() })[f] ?? f;

	function begin(item: CalculatedMetric | null) {
		formError = null;
		preview = null;
		editing = item ? item.id : 0;
		name = item?.name ?? '';
		const calc = item?.calculation;
		kind = calc?.kind ?? 'ratio';
		numerator = calc?.kind === 'ratio' ? calc.numerator : '';
		denominator = calc?.kind === 'ratio' ? calc.denominator : '';
		percent = calc?.kind === 'ratio' ? (calc.percent ?? false) : true;
		inputs = calc?.kind === 'sum' ? calc.inputs.join('\n') : '';
		metric = calc?.kind === 'delta' || calc?.kind === 'average' ? calc.metric : '';
		const window = calc?.kind === 'delta' || calc?.kind === 'average' ? splitDuration(calc.window_secs, 1, WINDOW_UNITS) : { value: 1, unit: 'h' as DurationUnit };
		windowText = String(window.value);
		windowUnit = window.unit;
		counter = calc?.kind === 'delta' ? (calc.counter ?? false) : false;
		fn = calc?.kind === 'average' ? (calc.function ?? 'avg') : 'avg';
	}

	/** The form as a calculation, or null with the reason in `formError`. */
	function build(): Calculation | null {
		formError = null;
		const seconds = toStored(windowText, windowUnit, 1, true);
		if (kind === 'ratio') {
			if (!numerator.trim() || !denominator.trim()) return fail(m.alerts_calc_error_metric());
			return { kind: 'ratio', numerator: numerator.trim(), denominator: denominator.trim(), percent };
		}
		if (kind === 'sum') {
			const lines = inputs.split('\n').map((line) => line.trim()).filter(Boolean);
			if (lines.length < 2) return fail(m.alerts_calc_error_inputs());
			return { kind: 'sum', inputs: lines };
		}
		if (!metric.trim()) return fail(m.alerts_calc_error_metric());
		if (seconds === null || seconds < 60 || seconds > 14 * 86_400) return fail(m.alerts_calc_error_window());
		if (kind === 'delta') return { kind: 'delta', metric: metric.trim(), window_secs: seconds, counter };
		return { kind: 'average', metric: metric.trim(), window_secs: seconds, function: fn as (typeof FUNCTIONS)[number] };
	}

	function fail(message: string): null {
		formError = message;
		return null;
	}

	async function check() {
		preview = null;
		const calculation = build();
		if (!calculation) return;
		checking = true;
		try {
			preview = await previewCalculatedMetric(calculation);
		} catch (cause) {
			formError = cause instanceof Error ? cause.message : m.alerts_calc_save_error();
		} finally {
			checking = false;
		}
	}

	async function submit(event: SubmitEvent) {
		event.preventDefault();
		if (!NAME.test(name.trim())) {
			formError = m.alerts_calc_error_name();
			return;
		}
		const calculation = build();
		if (!calculation) return;
		saving = true;
		try {
			const payload = { name: name.trim(), calculation };
			if (editing) await updateCalculatedMetric(editing, payload);
			else await createCalculatedMetric(payload);
			editing = null;
			await load();
		} catch (cause) {
			formError = cause instanceof Error ? cause.message : m.alerts_calc_save_error();
		} finally {
			saving = false;
		}
	}

	async function remove(item: CalculatedMetric) {
		try {
			await deleteCalculatedMetric(item.id);
			await load();
		} catch (cause) {
			loadError = cause instanceof Error ? cause.message : m.alerts_calc_save_error();
		}
	}
</script>

<Disclosure title={m.alerts_calc_title()} summary={items.length > 0 ? String(items.length) : undefined} bind:open class="mb-4">
	<div class="grid gap-3">
		<p class="text-[0.8125rem] text-ink-2">{m.alerts_calc_description()}</p>

		{#if loadError}
			<p class="text-[0.8125rem] font-medium text-warning-ink" role="alert">{loadError}</p>
		{/if}

		{#if items.length === 0 && !loadError}
			<p class="text-[0.8125rem] text-ink-2">{m.alerts_calc_empty()}</p>
		{/if}

		{#each items as item (item.id)}
			<div class="flex flex-wrap items-start justify-between gap-x-4 gap-y-2 rounded-lg border border-line px-3 py-2">
				<div class="min-w-0">
					<p class="truncate font-mono text-[0.8125rem] font-semibold text-ink">{item.metric}</p>
					<p class="text-[0.8125rem] text-ink-2">{kindLabel(item.calculation.kind)}</p>
					<p class="break-all font-mono text-[0.75rem] text-ink-2">{item.expression}</p>
				</div>
				{#if canEdit}
					<div class="flex items-center gap-2">
						<Button variant="ghost" size="sm" onclick={() => begin(item)}>{m.alerts_calc_edit()}</Button>
						<Confirm onconfirm={() => remove(item)} confirmLabel={m.alerts_calc_delete_confirm({ name: item.name })}>{m.alerts_calc_delete()}</Confirm>
					</div>
				{/if}
			</div>
		{/each}

		{#if canEdit && editing === null}
			<div><Button variant="secondary" size="sm" onclick={() => begin(null)}>{m.alerts_calc_add()}</Button></div>
		{/if}

		{#if editing !== null}
			<form class="grid gap-3 rounded-lg border border-line-strong p-3" onsubmit={submit}>
				<div class="grid gap-3 sm:grid-cols-2">
					<Field label={m.alerts_calc_name()} for="calc-name" required help={m.alerts_calc_name_help()}>
						<input id="calc-name" class="input font-mono text-[0.8125rem]" bind:value={name} autocomplete="off" spellcheck="false" />
					</Field>
					<Field label={m.alerts_calc_kind()} for="calc-kind">
						<select id="calc-kind" class="input" bind:value={kind}>
							{#each KINDS as k (k)}
								<option value={k}>{kindLabel(k)}</option>
							{/each}
						</select>
					</Field>
				</div>

				{#if kind === 'ratio'}
					<div class="grid gap-3 sm:grid-cols-2">
						<Field label={m.alerts_calc_numerator()} for="calc-numerator">
							<input id="calc-numerator" class="input font-mono text-[0.8125rem]" bind:value={numerator} autocomplete="off" spellcheck="false" />
						</Field>
						<Field label={m.alerts_calc_denominator()} for="calc-denominator">
							<input id="calc-denominator" class="input font-mono text-[0.8125rem]" bind:value={denominator} autocomplete="off" spellcheck="false" />
						</Field>
					</div>
					<label class="inline-flex min-h-10 items-center gap-2 text-sm text-ink">
						<input type="checkbox" class="size-4 accent-[var(--c-signal)]" bind:checked={percent} />
						{m.alerts_calc_percent()}
					</label>
				{:else if kind === 'sum'}
					<Field label={m.alerts_calc_inputs()} for="calc-inputs">
						<textarea id="calc-inputs" class="input font-mono text-[0.8125rem]" rows="3" bind:value={inputs} spellcheck="false"></textarea>
					</Field>
				{:else}
					<div class="grid gap-3 sm:grid-cols-3">
						<Field label={m.alerts_calc_metric()} for="calc-metric" class="sm:col-span-2">
							<input id="calc-metric" class="input font-mono text-[0.8125rem]" bind:value={metric} autocomplete="off" spellcheck="false" />
						</Field>
						<Field label={m.alerts_calc_window()} for="calc-window">
							<UnitInput id="calc-window" bind:value={windowText} bind:unit={windowUnit} choices={WINDOW_UNITS} label={m.alerts_calc_window()} min={1} />
						</Field>
					</div>
					{#if kind === 'delta'}
						<label class="inline-flex min-h-10 items-center gap-2 text-sm text-ink">
							<input type="checkbox" class="size-4 accent-[var(--c-signal)]" bind:checked={counter} />
							{m.alerts_calc_counter()}
						</label>
					{:else}
						<Field label={m.alerts_calc_function()} for="calc-function" class="sm:max-w-xs">
							<select id="calc-function" class="input" bind:value={fn}>
								{#each FUNCTIONS as f (f)}
									<option value={f}>{fnLabel(f)}</option>
								{/each}
							</select>
						</Field>
					{/if}
				{/if}

				{#if name.trim()}
					<p class="break-all text-[0.8125rem] text-ink-2">{m.alerts_calc_cite({ metric: `dumbmonit_calc_${name.trim()}` })}</p>
				{/if}
				{#if preview}
					<p class="tnum break-all text-[0.8125rem] text-ink-2" aria-live="polite">
						{m.alerts_calc_preview_result({ count: preview.total })}
						<span class="font-mono">{preview.expression}</span>
					</p>
				{/if}
				{#if formError}
					<p class="text-[0.8125rem] font-medium text-warning-ink" role="alert">{formError}</p>
				{/if}

				<div class="flex flex-wrap items-center gap-2">
					<Button type="submit" variant="primary" size="sm" loading={saving}>{m.alerts_calc_save()}</Button>
					<Button type="button" variant="ghost" size="sm" loading={checking} onclick={check}>{m.alerts_calc_preview()}</Button>
					<Button type="button" variant="ghost" size="sm" disabled={saving} onclick={() => (editing = null)}>{m.alerts_form_cancel()}</Button>
				</div>
			</form>
		{/if}
	</div>
</Disclosure>
