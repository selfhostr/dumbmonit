<script lang="ts">
	/**
	 * The highest (or lowest) series of a MetricsQL query right now, as the
	 * kit's sorted bars: `topk` / `bottomk` run on the server, so only the
	 * rows shown cross the network.
	 */
	import { untrack } from 'svelte';
	import { queryInstant, toApiError } from '#lib/api/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import { ErrorNotice, Skeleton } from '#lib/ui/index.js';
	import { TopN, type TopItem } from '#lib/viz/index.js';
	import { alertsStore } from '#lib/stores/alerts.svelte.js';
	import { formatValue, topQuery } from '#lib/dashboards/widgets.js';
	import { seriesLabel } from './series-label.js';

	interface Props {
		query: string;
		unit: string;
		limit: number;
		order: 'desc' | 'asc';
		/** Accessible name of the list: the widget's title. */
		label: string;
		tick: number;
	}

	let { query, unit, limit, order, label, tick }: Props = $props();

	let items = $state<TopItem[] | null>(null);
	let error = $state<unknown>(null);

	const names = $derived(new Map(alertsStore.targets.map((t) => [String(t.id), t.name])));

	$effect(() => {
		void tick;
		const text = topQuery(query, limit, order);
		const known = untrack(() => names);
		const controller = new AbortController();
		queryInstant(text, controller.signal)
			.then((rows) => {
				items = rows
					.map((row, i) => ({
						key: `${i}:${JSON.stringify(row.metric)}`,
						label: seriesLabel(row.metric, known, query),
						value: Number.parseFloat(row.values.at(-1)?.[1] ?? '')
					}))
					.filter((item) => Number.isFinite(item.value));
				error = null;
			})
			.catch((cause) => {
				if (cause instanceof DOMException && cause.name === 'AbortError') return;
				error = cause;
			});
		return () => controller.abort();
	});

	const format = (value: number) => (unit ? `${formatValue(value)} ${unit}` : formatValue(value));
</script>

{#if error}
	<ErrorNotice {error} title={toApiError(error).message} compact />
{:else if items === null}
	<Skeleton rows={3} class="h-6 w-full" />
{:else if items.length === 0}
	<p class="text-sm text-ink-2">{m.dashboards_widget_no_data()}</p>
{:else}
	<TopN {items} {limit} {format} {label} />
{/if}
