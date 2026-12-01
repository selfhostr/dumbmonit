<script lang="ts">
	/** The content of one widget, by its kind. */
	import { m } from '#lib/paraglide/messages.js';
	import type { DashboardWidget } from '#lib/api/dashboards.js';
	import { cfgNumber, cfgSeries, cfgString, isOverviewKind } from '#lib/dashboards/widgets.js';
	import ChartWidget from './ChartWidget.svelte';
	import StatWidget from './StatWidget.svelte';
	import GroupWidget from './GroupWidget.svelte';
	import TopWidget from './TopWidget.svelte';
	import MapWidget from './MapWidget.svelte';
	import OverviewWidget from './OverviewWidget.svelte';

	interface Props {
		widget: DashboardWidget;
		/** Its title as shown, for the accessible names. */
		title: string;
		/** Seconds back from now. */
		range: number;
		tick: number;
	}

	let { widget, title, range, tick }: Props = $props();
</script>

{#if widget.type === 'chart'}
	<ChartWidget series={cfgSeries(widget)} unit={cfgString(widget, 'unit')} {range} {tick} />
{:else if widget.type === 'stat'}
	<StatWidget
		query={cfgString(widget, 'query')}
		unit={cfgString(widget, 'unit')}
		warn={cfgNumber(widget, 'warn')}
		crit={cfgNumber(widget, 'crit')}
		direction={cfgString(widget, 'direction') === 'below' ? 'below' : 'above'}
		{tick}
	/>
{:else if widget.type === 'group'}
	<GroupWidget folder={cfgString(widget, 'folder')} />
{:else if widget.type === 'top'}
	<TopWidget
		query={cfgString(widget, 'query')}
		unit={cfgString(widget, 'unit')}
		limit={cfgNumber(widget, 'limit') ?? 5}
		order={cfgString(widget, 'order') === 'asc' ? 'asc' : 'desc'}
		label={title}
		{tick}
	/>
{:else if widget.type === 'map'}
	<MapWidget {tick} />
{:else if isOverviewKind(widget.type)}
	<OverviewWidget kind={widget.type} {tick} />
{:else}
	<p class="text-sm text-ink-2">{m.dashboards_widget_unknown()}</p>
{/if}
