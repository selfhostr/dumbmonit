<script lang="ts">
	/**
	 * One to four MetricsQL queries over the dashboard's window, on the shared
	 * uPlot chart. A query that returns several series draws each of them (up
	 * to twelve lines in all); its legend, when set, names them.
	 */
	import { untrack } from 'svelte';
	import { queryRange, toApiError } from '#lib/api/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import Chart, { type Serie } from '#lib/components/Chart.svelte';
	import { ErrorNotice, Skeleton } from '#lib/ui/index.js';
	import { alertsStore } from '#lib/stores/alerts.svelte.js';
	import { stepFor } from '#lib/dashboards/widgets.js';
	import { seriesLabel } from './series-label.js';

	interface Props {
		series: { query: string; label: string }[];
		unit: string;
		/** Seconds back from now. */
		range: number;
		/** Changes on every refresh. */
		tick: number;
	}

	let { series, unit, range, tick }: Props = $props();

	const MAX_LINES = 12;
	let lines = $state<Serie[] | null>(null);
	let error = $state<unknown>(null);
	let height = $state(160);
	let body = $state<HTMLDivElement | null>(null);

	const names = $derived(new Map(alertsStore.targets.map((t) => [String(t.id), t.name])));

	/** A string, so moving the widget around (a new object each time) does not query again. */
	const spec = $derived(JSON.stringify(series.filter((s) => s.query.trim() !== '')));

	$effect(() => {
		void tick;
		const wanted = JSON.parse(spec) as { query: string; label: string }[];
		const seconds = range;
		// Names only label the lines: a renamed monitor waits for the next refresh.
		const known = untrack(() => names);
		const controller = new AbortController();
		const end = Math.floor(Date.now() / 1000);
		const span = { start: (end - seconds) * 1000, end: end * 1000, step: stepFor(seconds) };
		Promise.all(wanted.map((s) => queryRange({ query: s.query, ...span }, controller.signal)))
			.then((answers) => {
				const out: Serie[] = [];
				answers.forEach((rows, i) => {
					const own = wanted[i].label;
					for (const row of rows) {
						const found = seriesLabel(row.metric, known, wanted[i].query);
						out.push({
							label: own ? (rows.length > 1 ? `${own} · ${found}` : own) : found,
							points: row.values
								.map(([ts, value]) => [ts, Number.parseFloat(value)] as [number, number])
								.filter(([, value]) => Number.isFinite(value))
						});
					}
				});
				lines = out.slice(0, MAX_LINES);
				error = null;
			})
			.catch((cause) => {
				if (cause instanceof DOMException && cause.name === 'AbortError') return;
				error = cause;
			});
		return () => controller.abort();
	});

	$effect(() => {
		if (!body) return;
		const observer = new ResizeObserver((entries) => {
			height = Math.max(100, Math.floor(entries[0].contentRect.height) - 4);
		});
		observer.observe(body);
		return () => observer.disconnect();
	});
</script>

<div bind:this={body} class="h-full min-h-24">
	{#if error}
		<ErrorNotice {error} title={toApiError(error).message} compact />
	{:else if lines === null}
		<Skeleton class="h-full min-h-24 w-full" />
	{:else if lines.length === 0 || lines.every((s) => s.points.length === 0)}
		<p class="text-sm text-ink-2">{m.dashboards_widget_no_data()}</p>
	{:else}
		<Chart series={lines} {height} {unit} />
	{/if}
</div>
