<script lang="ts">
	/**
	 * One number: the first series of an instant MetricsQL query (an
	 * aggregation such as `avg(…)` gives exactly one), judged against the
	 * widget's warning and critical thresholds. The level is a word on a
	 * plate, never a colour alone.
	 */
	import { queryInstant, toApiError } from '#lib/api/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import { ErrorNotice, Plate, Skeleton } from '#lib/ui/index.js';
	import { formatValue, statLevel, type StatLevel } from '#lib/dashboards/widgets.js';

	interface Props {
		query: string;
		unit: string;
		warn?: number;
		crit?: number;
		direction: 'above' | 'below';
		tick: number;
	}

	let { query, unit, warn, crit, direction, tick }: Props = $props();

	let value = $state<number | null | undefined>(undefined);
	let error = $state<unknown>(null);

	$effect(() => {
		void tick;
		const text = query;
		const controller = new AbortController();
		queryInstant(text, controller.signal)
			.then((rows) => {
				const raw = rows[0]?.values.at(-1)?.[1];
				const parsed = raw === undefined ? Number.NaN : Number.parseFloat(raw);
				value = Number.isFinite(parsed) ? parsed : null;
				error = null;
			})
			.catch((cause) => {
				if (cause instanceof DOMException && cause.name === 'AbortError') return;
				error = cause;
			});
		return () => controller.abort();
	});

	const level = $derived<StatLevel>(statLevel(value ?? null, warn, crit, direction));
	const TONE = { none: 'ghost', ok: 'signal', warn: 'advisory', crit: 'warning' } as const;
	const WORD: Record<StatLevel, () => string> = {
		none: () => '',
		ok: () => m.dashboards_stat_ok(),
		warn: () => m.dashboards_stat_warn(),
		crit: () => m.dashboards_stat_crit()
	};
</script>

{#if error}
	<ErrorNotice {error} title={toApiError(error).message} compact />
{:else if value === undefined}
	<Skeleton class="h-10 w-24" />
{:else if value === null}
	<p class="text-sm text-ink-2">{m.dashboards_widget_no_data()}</p>
{:else}
	<div class="flex h-full flex-col justify-center gap-2">
		<p class="tnum flex flex-wrap items-baseline gap-x-1.5 text-4xl leading-none font-semibold tracking-tight text-ink">
			{formatValue(value)}
			{#if unit}<span class="text-base font-medium text-ink-2">{unit}</span>{/if}
		</p>
		{#if level !== 'none'}
			<div><Plate tone={TONE[level]} label={WORD[level]()} /></div>
		{/if}
	</div>
{/if}
