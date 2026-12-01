<script lang="ts">
	/**
	 * Settings of one widget: its title, then what its kind needs. Works on a
	 * copy; "Apply" hands the new widget back, the dashboard is saved later.
	 * Queries are MetricsQL with the explorer's completion.
	 */
	import { untrack } from 'svelte';
	import { Plus, X } from 'lucide-svelte';
	import { m } from '#lib/paraglide/messages.js';
	import type { CatalogMetric } from '#lib/api/types.js';
	import type { DashboardWidget } from '#lib/api/dashboards.js';
	import { alertsStore } from '#lib/stores/alerts.svelte.js';
	import { knownFolders } from '#lib/components/devices/folders.js';
	import { MAX_SERIES, MAX_TOP, cfgNumber, cfgSeries, cfgString } from '#lib/dashboards/widgets.js';
	import { Button, Field, Panel } from '#lib/ui/index.js';
	import QueryInput from '#lib/components/explore/QueryInput.svelte';

	interface Props {
		widget: DashboardWidget;
		catalog: readonly CatalogMetric[];
		kindLabel: string;
		onsave: (widget: DashboardWidget) => void;
		oncancel: () => void;
	}

	let { widget, catalog, kindLabel, onsave, oncancel }: Props = $props();

	// The editor is keyed on the widget: its first values are all it needs.
	const start = untrack(() => widget);
	let title = $state(start.title);
	let series = $state(cfgSeries(start).length > 0 ? cfgSeries(start) : [{ query: '', label: '' }]);
	let query = $state(cfgString(start, 'query'));
	let unit = $state(cfgString(start, 'unit'));
	let warn = $state(cfgNumber(start, 'warn')?.toString() ?? '');
	let crit = $state(cfgNumber(start, 'crit')?.toString() ?? '');
	let direction = $state<'above' | 'below'>(cfgString(start, 'direction') === 'below' ? 'below' : 'above');
	let folder = $state(cfgString(start, 'folder'));
	let limit = $state(cfgNumber(start, 'limit') ?? 5);
	let order = $state<'desc' | 'asc'>(cfgString(start, 'order') === 'asc' ? 'asc' : 'desc');
	let problem = $state<string | null>(null);
	let thresholdProblem = $state<string | null>(null);

	const folders = $derived(knownFolders(alertsStore.targets));
	const id = `widget-${start.id}`;

	function number(text: string): number | undefined | null {
		if (text.trim() === '') return undefined;
		const parsed = Number(text.replace(',', '.'));
		return Number.isFinite(parsed) ? parsed : null;
	}

	function save(event: SubmitEvent) {
		event.preventDefault();
		problem = null;
		thresholdProblem = null;
		let config: Record<string, unknown>;
		switch (widget.type) {
			case 'chart': {
				const kept = series.map((s) => ({ query: s.query.trim(), label: s.label.trim() })).filter((s) => s.query !== '');
				if (kept.length === 0) {
					problem = m.dashboards_editor_query_required();
					return;
				}
				config = { series: kept, unit: unit.trim() };
				break;
			}
			case 'stat': {
				const w = number(warn);
				const c = number(crit);
				if (w === null || c === null) {
					thresholdProblem = m.dashboards_editor_threshold_number();
					return;
				}
				if (!query.trim()) {
					problem = m.dashboards_editor_query_required();
					return;
				}
				config = { query: query.trim(), unit: unit.trim(), direction };
				if (w !== undefined) config.warn = w;
				if (c !== undefined) config.crit = c;
				break;
			}
			case 'group':
				config = { folder };
				break;
			case 'top':
				if (!query.trim()) {
					problem = m.dashboards_editor_query_required();
					return;
				}
				config = { query: query.trim(), unit: unit.trim(), limit: Math.min(MAX_TOP, Math.max(1, Math.round(limit) || 5)), order };
				break;
			default:
				config = {};
		}
		onsave({ ...widget, title: title.trim(), config });
	}

	const queryHelp = $derived(m.dashboards_editor_query_help());
</script>

{#snippet unitField()}
	<Field label={m.dashboards_editor_unit()} for={`${id}-unit`} help={m.dashboards_editor_unit_help()}>
		<input id={`${id}-unit`} class="input max-w-40" maxlength="16" bind:value={unit} autocomplete="off" />
	</Field>
{/snippet}

<Panel title={m.dashboards_editor_title({ kind: kindLabel })}>
	<form class="flex max-w-2xl flex-col gap-4" onsubmit={save}>
		<Field label={m.dashboards_editor_name()} for={`${id}-title`} help={m.dashboards_editor_name_help()}>
			<input id={`${id}-title`} class="input" maxlength="80" bind:value={title} autocomplete="off" />
		</Field>

		{#if widget.type === 'chart'}
			{#each series as line, i (i)}
				<fieldset class="flex min-w-0 flex-col gap-3 rounded-lg border border-line p-3">
					<legend class="px-1 text-sm font-semibold text-ink">{m.dashboards_editor_series_n({ n: i + 1 })}</legend>
					<Field label={m.dashboards_editor_query()} for={`${id}-q${i}`} help={i === 0 ? queryHelp : undefined} error={i === 0 ? problem : null}>
						<QueryInput id={`${id}-q${i}`} bind:value={line.query} {catalog} rows={2} placeholder="avg(dumbmonit_cpu_usage_percent)" />
					</Field>
					<div class="flex flex-wrap items-end gap-3">
						<Field label={m.dashboards_editor_series_label()} for={`${id}-l${i}`} class="min-w-0 flex-1">
							<input id={`${id}-l${i}`} class="input" maxlength="60" bind:value={line.label} autocomplete="off" />
						</Field>
						{#if series.length > 1}
							<Button variant="ghost" onclick={() => (series = series.filter((_, j) => j !== i))}>
								<X class="size-4" aria-hidden="true" />{m.dashboards_editor_series_remove()}
							</Button>
						{/if}
					</div>
				</fieldset>
			{/each}
			{#if series.length < MAX_SERIES}
				<div>
					<Button size="sm" onclick={() => (series = [...series, { query: '', label: '' }])}>
						<Plus class="size-4" aria-hidden="true" />{m.dashboards_editor_series_add()}
					</Button>
				</div>
			{/if}
			{@render unitField()}
		{:else if widget.type === 'stat' || widget.type === 'top'}
			<Field label={m.dashboards_editor_query()} for={`${id}-query`} help={queryHelp} error={problem}>
				<QueryInput id={`${id}-query`} bind:value={query} {catalog} rows={2} placeholder="avg(dumbmonit_cpu_usage_percent)" />
			</Field>
			{@render unitField()}
			{#if widget.type === 'stat'}
				<div class="grid gap-4 sm:grid-cols-3">
					<Field label={m.dashboards_editor_direction()} for={`${id}-direction`}>
						<select id={`${id}-direction`} class="input" bind:value={direction}>
							<option value="above">{m.dashboards_editor_direction_above()}</option>
							<option value="below">{m.dashboards_editor_direction_below()}</option>
						</select>
					</Field>
					<Field label={m.dashboards_editor_warn()} for={`${id}-warn`}>
						<input id={`${id}-warn`} class="input tnum" inputmode="decimal" bind:value={warn} autocomplete="off" />
					</Field>
					<Field label={m.dashboards_editor_crit()} for={`${id}-crit`} error={thresholdProblem}>
						<input id={`${id}-crit`} class="input tnum" inputmode="decimal" bind:value={crit} autocomplete="off" />
					</Field>
				</div>
			{:else}
				<div class="grid gap-4 sm:grid-cols-2">
					<Field label={m.dashboards_editor_limit()} for={`${id}-limit`}>
						<input id={`${id}-limit`} class="input tnum max-w-32" type="number" min="1" max={MAX_TOP} bind:value={limit} />
					</Field>
					<Field label={m.dashboards_editor_order()} for={`${id}-order`}>
						<select id={`${id}-order`} class="input" bind:value={order}>
							<option value="desc">{m.dashboards_editor_order_desc()}</option>
							<option value="asc">{m.dashboards_editor_order_asc()}</option>
						</select>
					</Field>
				</div>
			{/if}
		{:else if widget.type === 'group'}
			<Field label={m.dashboards_editor_folder()} for={`${id}-folder`} help={m.dashboards_editor_folder_help()}>
				<select id={`${id}-folder`} class="input" bind:value={folder}>
					<option value="">{m.dashboards_editor_folder_all()}</option>
					{#each folders as name (name)}
						<option value={name}>{name}</option>
					{/each}
					{#if folder && !folders.includes(folder)}
						<option value={folder}>{folder}</option>
					{/if}
				</select>
			</Field>
		{:else if widget.type === 'map'}
			<p class="text-sm text-ink-2">{m.dashboards_editor_map_note()}</p>
		{:else}
			<p class="text-sm text-ink-2">{m.dashboards_editor_overview_note()}</p>
		{/if}

		<div class="flex flex-wrap gap-2">
			<Button type="submit" variant="primary">{m.dashboards_editor_apply()}</Button>
			<Button onclick={oncancel}>{m.dashboards_cancel()}</Button>
		</div>
	</form>
</Panel>
