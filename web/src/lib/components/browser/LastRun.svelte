<script lang="ts">
	import { m } from '#lib/paraglide/messages.js';
	/**
	 * The latest run of a browser monitor: how it ended, each step with its
	 * result and time, why it failed and the screenshot taken at the failing
	 * step. Before the first run it says so. Reloads when `refreshKey` changes
	 * (the page reloads its data after a check).
	 */
	import { browserLast, browserScreenshotUrl, type BrowserLastRun, type TargetId } from '#lib/api/index.js';
	import { formatDateTime, formatLatency, formatRelative } from '#lib/format.js';
	import { EmptyState, ErrorNotice, Panel, Skeleton } from '#lib/ui/index.js';
	import { actionLabel, errorKindLabel } from './labels';
	import Screenshot from './Screenshot.svelte';
	import StepStatus from './StepStatus.svelte';

	interface Props {
		targetId: TargetId;
		/** Changes after each new check: the panel reads the latest run again. */
		refreshKey?: unknown;
	}

	let { targetId, refreshKey = undefined }: Props = $props();

	let run = $state<BrowserLastRun | null>(null);
	let loaded = $state(false);
	let failure = $state<unknown>(null);

	async function load(signal?: AbortSignal) {
		try {
			run = await browserLast(targetId, signal);
			failure = null;
		} catch (cause) {
			if (signal?.aborted) return;
			failure = cause;
		} finally {
			if (!signal?.aborted) loaded = true;
		}
	}

	$effect(() => {
		void [targetId, refreshKey];
		const controller = new AbortController();
		void load(controller.signal);
		return () => controller.abort();
	});

	function title(step: BrowserLastRun['steps'][number]): string {
		const named = step.name?.trim();
		if (named) return named;
		const action = step.action ? actionLabel(step.action) : m.browser_step_untitled({ number: String(step.index) });
		return step.url ? `${action} ${step.url}` : action;
	}
</script>

<Panel title={m.browser_last_title()} description={m.browser_last_desc()} class="mt-8">
	{#if failure}
		<ErrorNotice error={failure} title={m.browser_last_error()} onretry={() => void load()} />
	{:else if !loaded}
		<Skeleton class="h-24 w-full" />
	{:else if !run}
		<EmptyState title={m.browser_last_empty_title()} description={m.browser_last_empty_desc()} />
	{:else}
		<div class="grid min-w-0 gap-4">
			<p class="flex flex-wrap items-center gap-x-3 gap-y-1 text-sm text-ink-2">
				<StepStatus ok={run.ok} />
				<span class="tnum">{formatLatency(run.duration_ms / 1000)}</span>
				<span title={formatDateTime(run.ran_at)}>{formatRelative(run.ran_at)}</span>
			</p>
			{#if run.final_url}
				<p class="min-w-0 text-[0.8125rem] text-ink-2">
					{m.browser_last_final_url()} <span class="ltr inline-block max-w-full break-all align-bottom font-mono">{run.final_url}</span>
				</p>
			{/if}
			{#if run.error}
				<p class="min-w-0 text-sm font-medium text-warning-ink" role="status">
					{#if run.error_kind}<span class="font-semibold">{errorKindLabel(run.error_kind)}</span>{/if}
					<span class="block [overflow-wrap:anywhere]" dir="auto">{run.error}</span>
				</p>
			{/if}

			<ol class="divide-y divide-line">
				{#each run.steps as step (step.index)}
					<li class="grid grid-cols-[1.5rem_minmax(0,1fr)] items-start gap-x-3 gap-y-0.5 py-2.5">
						<span class="tnum pt-px text-end text-[0.8125rem] font-semibold text-ink-3" aria-hidden="true">{step.index}</span>
						<div class="min-w-0">
							<p dir="auto" class={`[overflow-wrap:anywhere] text-sm font-semibold ${step.ok === null ? 'text-ink-3' : 'text-ink'}`}>{title(step)}</p>
							<StepStatus ok={step.ok} durationMs={step.duration_ms} status={step.status} />
							{#if step.ok === false && step.error}
								<p class="mt-0.5 [overflow-wrap:anywhere] text-[0.8125rem] font-medium text-warning-ink" dir="auto">{step.error}</p>
							{/if}
						</div>
					</li>
				{/each}
			</ol>

			{#if run.has_screenshot}
				<div class="grid gap-2">
					<p class="text-sm font-semibold text-ink">{m.browser_last_screenshot()}</p>
					{#if run.screenshot_taken_at}
						<p class="text-[0.8125rem] text-ink-2">
							{run.screenshot_step
								? m.browser_last_screenshot_at_step({ step: String(run.screenshot_step), when: formatDateTime(run.screenshot_taken_at) })
								: m.browser_last_screenshot_at({ when: formatDateTime(run.screenshot_taken_at) })}
						</p>
					{/if}
					<Screenshot src={browserScreenshotUrl(targetId, run.screenshot_taken_at)} step={run.screenshot_step} />
				</div>
			{/if}
		</div>
	{/if}
</Panel>
