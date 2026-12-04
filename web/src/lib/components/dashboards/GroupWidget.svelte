<script lang="ts">
	/**
	 * The monitors of one folder (its subfolders included; none chosen: every
	 * monitor), worst first, from the shared store the rest of the interface
	 * reads. One line sums it up; each row is a link to the monitor.
	 */
	import { withBase } from '#lib/paths.js';
	import { m } from '#lib/paraglide/messages.js';
	import { alertsStore } from '#lib/stores/alerts.svelte.js';
	import { STATE_LABEL, STATE_TONE, displayState, type TargetState } from '#lib/format.js';
	import { inFolder } from '#lib/dashboards/widgets.js';
	import { ErrorNotice, Led, Plate, Skeleton } from '#lib/ui/index.js';

	interface Props {
		folder: string;
	}

	let { folder }: Props = $props();

	/** From the worst: what to read first. */
	const SEVERITY: TargetState[] = ['offline', 'down', 'misconfigured', 'pending', 'unknown', 'disabled', 'online'];

	const rows = $derived(
		alertsStore.targets
			.filter((t) => inFolder(t.group_name ?? '', folder))
			.map((t) => ({ target: t, state: displayState(t, alertsStore.probes.get(t.id)) }))
			.sort((a, b) => SEVERITY.indexOf(a.state) - SEVERITY.indexOf(b.state) || a.target.name.localeCompare(b.target.name))
	);
	const problems = $derived(rows.filter((r) => STATE_TONE[r.state] === 'warning' || STATE_TONE[r.state] === 'advisory').length);
</script>

{#if alertsStore.updatedAt === null && alertsStore.lastError}
	<ErrorNotice error={alertsStore.lastError} compact />
{:else if alertsStore.loading}
	<Skeleton class="h-16 w-full" />
{:else if rows.length === 0}
	<p class="text-sm text-ink-2">{m.dashboards_group_empty()}</p>
{:else}
	<div class="flex flex-col gap-2">
		<div>
			<Plate
				tone={problems === 0 ? 'signal' : 'warning'}
				label={problems === 0 ? m.dashboards_group_all_up({ count: rows.length }) : m.dashboards_group_problems({ problems, count: rows.length })}
			/>
		</div>
		<ul class="flex flex-col">
			{#each rows as row (row.target.id)}
				<li>
					<a href={withBase(`/targets/${row.target.id}`)} class="flex min-h-10 items-center gap-2.5 rounded-lg px-1 text-sm hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-signal">
						<Led tone={STATE_TONE[row.state]} size="sm" />
						<span class="min-w-0 flex-1 truncate text-ink" dir="auto">{row.target.name}</span>
						<span class={`shrink-0 text-xs ${STATE_TONE[row.state] === 'warning' ? 'font-semibold text-warning-ink' : 'text-ink-2'}`}>{STATE_LABEL[row.state]}</span>
					</a>
				</li>
			{/each}
		</ul>
	</div>
{/if}
